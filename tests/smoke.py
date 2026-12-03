# Synthetic Xray webhooks and TCP streams. Run only via smoke.sh in isolated Docker network.
import json, socket, sys, threading, time, urllib.request
TOKEN = 'synthetic-smoke-token-not-production'
def server(port, tag):
    listener = socket.socket(); listener.bind(('0.0.0.0', port)); listener.listen()
    conn, peer = listener.accept()
    with conn:
        local = conn.getsockname()
        req = urllib.request.Request('http://127.0.0.1:9876/api/connection', method='POST', headers={'X-API-Key': TOKEN, 'Content-Type': 'application/json'}, data=json.dumps({'email':'same-test-account','inboundTag':tag,'source':f'{peer[0]}:{peer[1]}','inboundLocal':f'{local[0]}:{local[1]}'}).encode())
        with urllib.request.urlopen(req,timeout=5) as response:
            assert response.status == 202
        # Keep socket established while waiting for the classifier, then send continuously.
        time.sleep(1)
        until = time.monotonic()+22
        while time.monotonic()<until:
            try: conn.sendall(b'x'*65536)
            except OSError: break
    listener.close()
def client(port):
    with socket.create_connection(('shape-smoke-target',port),timeout=10) as conn:
        conn.settimeout(4); start=time.monotonic(); total=0; last=start; count=0; rates=[]
        while time.monotonic()-start<20:
            data=conn.recv(65536)
            if not data: break
            total+=len(data);count+=len(data);now=time.monotonic()
            if now-last>=1:
                rate=count*8/(now-last)/1e6
                print(f'port={port} elapsed={now-start:.1f} rate={rate:.2f} Mbit/s',flush=True)
                if 13<=now-start<=19: rates.append(rate)
                last=now;count=0
        assert rates, f'no sustained traffic on {port}'
        avg=sum(rates)/len(rates)
        lo,hi=(0.6,3.0) if port==11112 else (2.5,6.5)
        assert lo<=avg<=hi, f'port={port} late average={avg:.2f}, expected {lo}..{hi}'
        print(f'PASS port={port} late average={avg:.2f}',flush=True)
if sys.argv[1]=='server':
    a=threading.Thread(target=server,args=(11112,'WS_ADAPT'));b=threading.Thread(target=server,args=(11113,'WS_FIXED'));a.start();b.start();a.join();b.join()
else:
    from concurrent.futures import ThreadPoolExecutor
    with ThreadPoolExecutor(2) as pool:
        for f in [pool.submit(client,p) for p in (11112,11113)]:f.result()
