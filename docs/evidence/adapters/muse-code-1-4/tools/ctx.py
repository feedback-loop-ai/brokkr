import sys,re
pat=re.compile(sys.argv[1].encode()); w=int(sys.argv[2]) if len(sys.argv)>2 else 150; mx=int(sys.argv[3]) if len(sys.argv)>3 else 20
data=open('/var/tmp/probe-muse/scratch/strings.txt','rb').read()
n=0
for m in pat.finditer(data):
    s=data[max(0,m.start()-w):m.end()+w].replace(b'\n',b' | ')
    print(s.decode('utf-8','replace')); print('----'); n+=1
    if n>=mx: break
