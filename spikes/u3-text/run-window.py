"""Runs a test window and stops it if it does not close by itself."""
import subprocess
import sys

limit = float(sys.argv[1])
process = subprocess.Popen(sys.argv[2:], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
try:
    out, _ = process.communicate(timeout=limit)
except subprocess.TimeoutExpired:
    process.kill()
    out, _ = process.communicate()
    out += "\nSTOPPED after %s s\n" % limit
print(out)
