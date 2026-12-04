"""Deterministic stdio peer for transport lifecycle tests; no third-party packages."""
import json
import pathlib
import sys
import subprocess
import os

opened = {}
cancelled = []
waiting = None

def send(message):
    body = json.dumps(message).encode()
    sys.stdout.buffer.write(f'Content-Length: {len(body)}\r\n\r\n'.encode() + body)
    sys.stdout.buffer.flush()

def reply(request, value):
    send({'jsonrpc': '2.0', 'id': request['id'], 'result': value})

while True:
    header = sys.stdin.buffer.readline()
    if not header:
        break
    size = int(header.split(b':')[1])
    while sys.stdin.buffer.readline().strip():
        pass
    request = json.loads(sys.stdin.buffer.read(size))
    method = request.get('method')
    params = request.get('params', {})
    if method == 'initialize':
        reply(request, {'capabilities': {'textDocumentSync': 2, 'completionProvider': {}, 'hoverProvider': True}})
    elif method in ('textDocument/didOpen', 'textDocument/didChange'):
        doc = params['textDocument']
        opened[doc['uri']] = doc['version']
        # A stale notification must never overwrite current diagnostics.
        for version in (doc['version'], doc['version'] - 1):
            send({'jsonrpc': '2.0', 'method': 'textDocument/publishDiagnostics', 'params': {
                'uri': doc['uri'], 'version': version, 'diagnostics': [{'message': str(version)}]}})
        if waiting:
            reply(waiting, {'contents': 'obsolete'})
            waiting = None
    elif method == 'textDocument/didClose':
        opened.pop(params['textDocument']['uri'], None)
    elif method == 'textDocument/hover':
        waiting = request
        pathlib.Path('waiting').write_text('ready')
    elif method == '$/cancelRequest':
        cancelled.append(params['id'])
    elif method in ('test/child', 'test/crash'):
        child = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(120)'])
        pathlib.Path('child-pid').write_text(str(child.pid))
        if method == 'test/crash':
            os._exit(1)
        reply(request, child.pid)
    elif method == 'test/state':
        reply(request, {'opened': opened, 'cancelled': cancelled})
    elif method == 'textDocument/completion':
        reply(request, [{'label': 'alive'}])
    elif method == 'exit':
        break
    elif 'id' in request:
        reply(request, None)
