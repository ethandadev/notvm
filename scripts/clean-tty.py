import re,sys
d=sys.stdin.buffer.read().decode('utf8','replace')
d=re.sub(r'\x1b\][^\x07\x1b]*(\x07|\x1b\\)','',d)
d=re.sub(r'\x1b\[[0-9;?]*[a-zA-Z]','',d).replace('\r','')
sys.stdout.write(d)
