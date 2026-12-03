#!/usr/bin/env python3
"""Local-only HTTP tunnel via SSH and docker exec; no server port publication.
Run on the administrator's computer, not on the node. SSH key auth required.
"""
import argparse, socketserver, subprocess, threading, shutil
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument('host',help='SSH alias or user@host')
parser.add_argument('--port',type=int,default=9876)
parser.add_argument('--container',default='shape')
a=parser.parse_args()
if a.host.startswith('-') or not all(c.isalnum() or c in '_.-' for c in a.container): parser.error('invalid host or container')
if not 1<=a.port<=65535 or not shutil.which('ssh'): parser.error('invalid port or missing ssh')
slots=threading.BoundedSemaphore(16)
class Handler(socketserver.BaseRequestHandler):
 def handle(self):
  if not slots.acquire(False): return
  p=None
  try:
   p=subprocess.Popen(['ssh','-T','-o','BatchMode=yes','-o','ConnectTimeout=5',a.host,'docker','exec','-i',a.container,'shape','--stdio-proxy'],stdin=subprocess.PIPE,stdout=subprocess.PIPE)
   self.request.settimeout(45)
   def upload():
    try:
     while True:
      b=self.request.recv(65536)
      if not b: break
      p.stdin.write(b);p.stdin.flush()
    except (OSError,ValueError): pass
    finally:
     try:p.stdin.close()
     except OSError:pass
   t=threading.Thread(target=upload,daemon=True);t.start()
   while True:
    b=p.stdout.read1(65536)
    if not b:break
    self.request.sendall(b)
  except (OSError,ValueError):pass
  finally:
   if p is not None:
    p.terminate()
    try:p.wait(timeout=2)
    except subprocess.TimeoutExpired:p.kill();p.wait()
   slots.release()
class Server(socketserver.ThreadingTCPServer):
 allow_reuse_address=True
 daemon_threads=True
with Server(('127.0.0.1',a.port),Handler) as server:
 print(f'Open http://127.0.0.1:{a.port}/ ; Ctrl+C to stop',flush=True)
 try:server.serve_forever()
 except KeyboardInterrupt:pass
