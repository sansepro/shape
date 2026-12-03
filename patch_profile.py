#!/usr/bin/env python3
"""Offline helper: add a webhook without replacing existing routing decisions."""
import argparse
import json
from pathlib import Path
import sys
import re

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('input', type=Path)
p.add_argument('output', type=Path)
p.add_argument('--config', type=Path, default=Path('shape-config/config.json'))
args = p.parse_args()
try:
    settings = json.loads(args.config.read_text())
    secret = settings['webhook_token']
    port = settings.get('webhook_port', 9876)
    backend = settings.get('event_backend', 'unix')
    name = settings.get('unix_socket', '@shape')
except (OSError, ValueError, KeyError, TypeError) as e:
    sys.exit(f'Cannot read shape config: {e}')
if not isinstance(secret, str) or len(secret) < 24 or secret.startswith('REPLACE_') or not all(33 <= ord(c) <= 126 for c in secret) or type(port) is not int or not 1 <= port <= 65535:
    sys.exit('Set valid webhook_token and webhook_port in config.json')
if backend not in ('unix', 'http') or not isinstance(name, str) or not re.fullmatch(r'@[a-zA-Z0-9_.-]{1,107}', name):
    sys.exit('Set event_backend (unix/http) and a valid abstract unix_socket in config.json')
url = f'{name}:/api/connection' if backend == 'unix' else f'http://127.0.0.1:{port}/api/connection'
if args.input.resolve() == args.output.resolve() or args.output.exists():
    sys.exit('Choose a new output file; original profile is preserved')
config = json.loads(args.input.read_text())
routing = config.setdefault('routing', {})
if routing.get('script'):
    sys.exit('Lua routing script: manual integration required')
rules = routing.setdefault('rules', [])
webhook = {'url': url, 'deduplication': 0, 'headers': {'X-API-Key': secret}}
existing = []
for i, rule in enumerate(rules):
    old = rule.get('webhook')
    # Only migrate a recognizable shape webhook with the same secret and deduplication.
    if old and old != webhook:
        known = (old == {**webhook, 'url': f'http://127.0.0.1:{port}/api/connection'}
                 or old == {**webhook, 'url': f'{name}:/api/connection'})
        if not known:
            existing.append(i)
if existing:
    sys.exit(f'Existing webhooks at rule indices {existing}; refusing to overwrite. Manual integration required.')
# A catch-all may suppress the second IP lookup pass in IPIfNonMatch.
# Never silently add it in that mode.
allowed = {'type', 'network', 'outboundTag', 'balancerTag', 'ruleTag', 'webhook'}
catchall = any(set(rule) <= allowed and set(rule.get('network', '').split(',')) == {'tcp', 'udp'} for rule in rules)
if not catchall and routing.get('domainStrategy') == 'IPIfNonMatch':
    sys.exit('IPIfNonMatch without a catch-all: adding a fallback may change routing. Manual integration required.')
for rule in rules:
    rule['webhook'] = webhook
outbounds = config.get('outbounds', [])
if not catchall and (not outbounds or not outbounds[0].get('tag')):
    sys.exit('Default first outbound has no tag; manual integration required')
# Xray uses first outbound when no rule matches. Preserve that default.
if not catchall:
    rules.append({'type': 'field', 'network': 'tcp,udp', 'outboundTag': outbounds[0]['tag'], 'webhook': webhook})
with args.output.open('x') as f:
    json.dump(config, f, indent=2, ensure_ascii=False)
    f.write('\n')
args.output.chmod(0o600)
print(f'Wrote {args.output}; inspect before applying in panel. Includes secret.')
