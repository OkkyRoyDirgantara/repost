"""Default settings of http.server: python.py <port> <folder>"""
import http.server
import sys
from functools import partial

handler = partial(http.server.SimpleHTTPRequestHandler, directory=sys.argv[2])
http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), handler).serve_forever()
