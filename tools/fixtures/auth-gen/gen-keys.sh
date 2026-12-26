cd "$(dirname "$0")"; mkdir -p keys; cd keys
openssl genrsa -out rsa.pkcs1.pem 2048 2>/dev/null
openssl pkcs8 -topk8 -nocrypt -in rsa.pkcs1.pem -out rsa.pkcs8.pem
openssl pkcs8 -topk8 -nocrypt -in rsa.pkcs1.pem -outform DER -out rsa.pkcs8.der
openssl rsa -in rsa.pkcs1.pem -pubout -out rsa.pub.pem 2>/dev/null
openssl genrsa -out rsa1024.pkcs1.pem 1024 2>/dev/null
openssl pkcs8 -topk8 -nocrypt -in rsa1024.pkcs1.pem -out rsa1024.pkcs8.pem
openssl pkcs8 -topk8 -passout pass:x -in rsa.pkcs1.pem -out rsa.encrypted.pem
for c in prime256v1:256 secp384r1:384 secp521r1:512; do
  n=${c#*:}; openssl ecparam -name ${c%:*} -genkey -noout -out ec$n.sec1.pem
  openssl ecparam -name ${c%:*} -genkey -out ec$n.params.pem
  openssl pkcs8 -topk8 -nocrypt -in ec$n.sec1.pem -out ec$n.pkcs8.pem
  openssl ec -in ec$n.sec1.pem -pubout -out ec$n.pub.pem 2>/dev/null
done
node -e 'const c=require("crypto");const p=c.generateKeyPairSync("rsa-pss",{modulusLength:2048,publicKeyEncoding:{type:"spki",format:"pem"},privateKeyEncoding:{type:"pkcs8",format:"pem"}});require("fs").writeFileSync("rsapss.pkcs8.pem",p.privateKey);require("fs").writeFileSync("rsapss.pub.pem",p.publicKey);'
node -e '
const fs=require("fs");const o={};
for(const f of fs.readdirSync(".").sort()){ if(f.endsWith(".pem")) o[f.replace(".pem","")]=fs.readFileSync(f,"utf8"); if(f.endsWith(".der")) o[f]=fs.readFileSync(f).toString("base64"); }
fs.writeFileSync("../keys.json",JSON.stringify(o,null,1)+"\n");'
