import gzip,hashlib,json,os,struct,sys,re
root, out = sys.argv[1:3]
ASR=("tinyasr","c2e03f26442ab2e4b9e14c3919a85eede2f86d84"); MT=("tinytranslate","7a5531ca12c0712394664dd7dc9f94d888c9a6c5")
files={}
def add(repo,rev,name):
    p=f"{root}/{repo}/models/{name}"; gz=open(p,'rb').read(); raw=gzip.decompress(gz)
    n=name[:-3]
    files[n]={"url":f"https://raw.githubusercontent.com/Pion2eer/{repo}/{rev}/models/{name}","size":len(gz),"sha256":hashlib.sha256(gz).hexdigest(),"raw_size":len(raw),"raw_sha256":hashlib.sha256(raw).hexdigest()}
    return raw
for f in sorted(os.listdir(f"{root}/tinyasr/models")):
    raw=add(*ASR,f)
for f in sorted(os.listdir(f"{root}/tinytranslate/models")):
    if f.endswith(".gz"): add(*MT,f)
json.dump(files,open(out,'w'),indent=0)
print(len(files),sum(v["size"] for v in files.values()))
