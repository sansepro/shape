# Synthetic event for the isolated ownership regression test.
import http.client
import json
import socket
import time

class UnixHTTP(http.client.HTTPConnection):
    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(5)
        self.sock.connect(b'\0shape')

with socket.socket() as listener:
    listener.bind(('0.0.0.0', 11112))
    listener.listen()
    conn, peer = listener.accept()
    with conn:
        local = conn.getsockname()
        body = json.dumps({'email': 'ownership-test', 'inboundTag': 'DEFAULT',
                           'source': f'{peer[0]}:{peer[1]}',
                           'inboundLocal': f'{local[0]}:{local[1]}'})
        http = UnixHTTP('localhost', timeout=5)
        try:
            http.request('POST', '/api/connection', body=body,
                         headers={'X-API-Key': 'synthetic-ownership-token-not-production'})
            response = http.getresponse()
            assert response.status == 202, response.status
            response.read()
        finally:
            http.close()
        time.sleep(90)
