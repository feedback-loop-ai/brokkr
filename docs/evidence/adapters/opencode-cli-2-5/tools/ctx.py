import sys,re
path,pat,before,after=sys.argv[1],sys.argv[2],int(sys.argv[3]),int(sys.argv[4])
maxn=int(sys.argv[5]) if len(sys.argv)>5 else 5
data=open(path,encoding='utf-8',errors='replace').read()
n=0
for m in re.finditer(pat,data):
    s=max(0,m.start()-before); print('=====@',m.start()); print(data[s:m.end()+after]); n+=1
    if n>=maxn: break
