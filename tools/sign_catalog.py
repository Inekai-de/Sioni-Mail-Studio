"""Offline publication tool. Requires Python 3.10+ and cryptography.
Run only from a reviewed local copy. Never store private keys in the project.
The public, signed updates/catalog-v1.json must be published on main.
"""
from pathlib import Path
from datetime import datetime, timezone, timedelta
from hashlib import sha256
import argparse, json, os, re, zipfile
from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

BASE = Path(__file__).resolve().parents[1]
def encode(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(',', ':')).encode()

def pin(data):
    return dict(length=len(data), hashes=dict(sha256=sha256(data).hexdigest()))

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('version')
    parser.add_argument('downloads', type=Path)
    parser.add_argument('keys', type=Path)
    parser.add_argument('--notes', required=True)
    parser.add_argument('--test', action='store_true')
    parser.add_argument('--previous', type=Path, default=BASE/'updates/catalog-v1.json')
    parser.add_argument('--out', type=Path, default=BASE/'updates/catalog-v1.json')
    args = parser.parse_args()
    if args.keys.resolve().is_relative_to(BASE):
        parser.error('Keep private keys outside the source tree.')
    if not re.fullmatch(r'[0-9]+(?:\.[0-9]+){1,3}(?:(?:a|b|rc)[0-9]+)?',args.version):
        parser.error('Invalid version')
    if not args.notes.strip() or len(args.notes)>1500 or any(ord(c)<32 for c in args.notes):
        parser.error('Use a single line of release notes.')
    root=json.loads((BASE/'assets/updates/root.json').read_bytes())['signed']
    now=datetime.now(timezone.utc).replace(microsecond=0)
    serial=int(now.timestamp())
    channel='test' if args.test else 'stable'
    releases=[]
    if args.previous.exists():
        previous=json.loads(args.previous.read_bytes())
        serial=max(serial,1+json.loads(previous['metadata/timestamp.json'])['signed']['version'])
        old=json.loads(previous['targets/catalog.json'])['releases']
        releases=[r for r in old if r['channel']!=channel and r['version']!=args.version]
    for kind,suffix in [('installer','Setup_Windows_x64'),('portable','Portable_Update_x64')]:
        file=args.downloads/f'Sioni_Mail_Studio_{args.version}_{suffix}.exe'
        data=file.read_bytes()
        tag='ProductVersion'.encode('utf-16le')+bytes(2)
        start=data.index(tag,data.index('VS_VERSION_INFO'.encode('utf-16le')))+len(tag)
        value=data[start:start+160].decode('utf-16le',errors='replace').lstrip(chr(0)).split(chr(0),1)[0].strip()
        if not data.startswith(b'MZ') or value!=args.version:
            parser.error('Missing version in '+file.name)
        digest=sha256(data).hexdigest()
        releases.append(dict(app_id='sioni-mail-studio',kind=kind,arch='x64',channel=channel,
            min_windows='10.0.19041',version=args.version,build=1,sha256=digest,length=len(data),
            target=f'packages/{digest}.exe',notes=args.notes))
    catalog=encode(dict(schema=1,releases=releases))
    targets={'catalog.json':pin(catalog)}
    for entry in releases:
        targets[entry['target']]=dict(length=entry['length'],hashes=dict(sha256=entry['sha256']))
    bundle={'targets/catalog.json':catalog.decode()}
    with zipfile.ZipFile(args.keys) as vault:
        def sign(role,days,**kwargs):
            keyid=root['roles'][role]['keyids'][0]
            key=serialization.load_pem_private_key(vault.read(role+'.pem'),password=None)
            public=key.public_key().public_bytes(serialization.Encoding.Raw,serialization.PublicFormat.Raw).hex()
            if not isinstance(key,Ed25519PrivateKey) or public!=root['keys'][keyid]['keyval']['public']:
                raise ValueError('Wrong signing key for '+role)
            expires=(now+timedelta(days=days)).strftime('%Y-%m-%dT%H:%M:%SZ')
            if expires>=root['expires']:
                raise ValueError('Rotate trust root first')
            payload=dict(_type=role,spec_version='1.0.31',version=serial,expires=expires,**kwargs)
            sig=key.sign(encode(payload))
            key.public_key().verify(sig,encode(payload))
            doc=encode(dict(signed=payload,signatures=[dict(keyid=keyid,sig=sig.hex())]))
            bundle['metadata/'+role+'.json']=doc.decode()
            return dict(version=serial,**pin(doc))
        link=sign('targets',365,targets=targets)
        link=sign('snapshot',270,meta={'targets.json':link})
        sign('timestamp',180,meta={'snapshot.json':link})
    args.out.parent.mkdir(parents=True,exist_ok=True)
    tmp=args.out.with_suffix('.tmp')
    tmp.write_bytes(encode(bundle)+b'\n')
    os.replace(tmp,args.out)
    print('Signed',args.out,'serial',serial,'renew before',json.loads(bundle['metadata/timestamp.json'])['signed']['expires'])

if __name__=='__main__':
    main()
