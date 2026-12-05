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
p.add_argument('--rule', type=Path, required=True, help='routing rule copied from Controller')
args = p.parse_args()
try:
    rule = json.loads(args.rule.read_text())
    webhook = rule['webhook']
    secret = webhook['headers']['X-API-Key']
    url = webhook['url']
except (OSError, ValueError, KeyError, TypeError) as e:
    sys.exit(f'Cannot read Controller rule: {e}')
if (not isinstance(secret, str) or len(secret) < 24 or not all(33 <= ord(c) <= 126 for c in secret)
        or not isinstance(url, str) or not re.fullmatch(r'@[a-zA-Z0-9_.-]{1,107}:/api/connection|http://127\.0\.0\.1:[1-9][0-9]{0,4}/api/connection', url)
        or webhook != {'url': url, 'deduplication': 0, 'headers': {'X-API-Key': secret}}):
    sys.exit('Invalid Controller webhook rule')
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
    if old and old != webhook:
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
