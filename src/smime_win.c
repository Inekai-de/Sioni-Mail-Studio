#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <wincrypt.h>
#include <commctrl.h>
#include <prsht.h>
#include <cryptuiapi.h>
#include <stdlib.h>
#include <string.h>
#define ENC (X509_ASN_ENCODING | PKCS_7_ASN_ENCODING)
#define MAX_CMS (80u * 1024u * 1024u)
typedef struct { BYTE *p; DWORD n; } SioniBytes;
void sm_free(void *p) { free(p); }
static BOOL alloc_result(SioniBytes *b, DWORD n) {
    if (n > MAX_CMS) { SetLastError(ERROR_FILE_TOO_LARGE); return FALSE; }
    b->n=n; b->p=(BYTE*)malloc(n?n:1); if (!b->p) SetLastError(ERROR_OUTOFMEMORY); return b->p != NULL;
}
static DWORD failure(void) { DWORD err=GetLastError(); return err ? err : ERROR_INVALID_DATA; }
static BOOL copy_cert(PCCERT_CONTEXT c, SioniBytes *b) {
    if (!c || !alloc_result(b,c->cbCertEncoded)) return FALSE;
    memcpy(b->p,c->pbCertEncoded,b->n); return TRUE;
}
static BOOL usage(PCCERT_CONTEXT c) {
    DWORD n=0,i; BOOL ok=FALSE;
    if(!CertGetEnhancedKeyUsage(c,0,NULL,&n)) return FALSE;
    PCERT_ENHKEY_USAGE u=(PCERT_ENHKEY_USAGE)malloc(n); if(!u)return FALSE;
    if(CertGetEnhancedKeyUsage(c,0,u,&n)) {
        if(u->cUsageIdentifier==0) ok=GetLastError()==CRYPT_E_NOT_FOUND;
        for(i=0;i<u->cUsageIdentifier;i++) if(!strcmp(u->rgpszUsageIdentifier[i],szOID_PKIX_KP_EMAIL_PROTECTION))ok=TRUE;
    }
    free(u); return ok;
}
static BOOL trusted(PCCERT_CONTEXT c) {
    CERT_CHAIN_PARA p={0}; CERT_CHAIN_POLICY_PARA policy={0}; CERT_CHAIN_POLICY_STATUS status={0};
    PCCERT_CHAIN_CONTEXT chain=NULL; LPSTR oid=(LPSTR)szOID_PKIX_KP_EMAIL_PROTECTION;
    p.cbSize=sizeof(p);p.RequestedUsage.Usage.cUsageIdentifier=1;p.RequestedUsage.Usage.rgpszUsageIdentifier=&oid;
    policy.cbSize=sizeof(policy);status.cbSize=sizeof(status);
    DWORD flags=CERT_CHAIN_CACHE_ONLY_URL_RETRIEVAL | CERT_CHAIN_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT | CERT_CHAIN_REVOCATION_CHECK_CACHE_ONLY;
    if(!CertGetCertificateChain(NULL,c,NULL,c->hCertStore,&p,flags,NULL,&chain))return FALSE;
    BOOL ok=CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_BASE,chain,&policy,&status) && !status.dwError;
    CertFreeCertificateChain(chain);return ok;
}
static DWORD flags_for(PCCERT_CONTEXT c) {
    DWORD n=0; BYTE k[2]={0}; BOOL present=CertFindExtension(szOID_KEY_USAGE,c->pCertInfo->cExtension,c->pCertInfo->rgExtension)!=NULL;
    BOOL readable=CertGetIntendedKeyUsage(ENC,c->pCertInfo,k,sizeof(k));
    BOOL current=CertVerifyTimeValidity(NULL,c->pCertInfo)==0 && usage(c);
    BOOL sign=current && (!present || (readable && (k[0]&(CERT_DIGITAL_SIGNATURE_KEY_USAGE|CERT_NON_REPUDIATION_KEY_USAGE))));
    BOOL encrypt=current && (!present || (readable && (k[0]&(CERT_KEY_ENCIPHERMENT_KEY_USAGE|CERT_KEY_AGREEMENT_KEY_USAGE))));
    return (sign?1:0)|(encrypt?2:0)|(CertGetCertificateContextProperty(c,CERT_KEY_PROV_INFO_PROP_ID,NULL,&n)?4:0);
}
DWORD sm_info(const BYTE *b,DWORD n,WCHAR *email,DWORD len,DWORD *flags) {
    PCCERT_CONTEXT c=CertCreateCertificateContext(ENC,b,n);if(!c)return failure();
    DWORD size=CertGetNameStringW(c,CERT_NAME_EMAIL_TYPE,0,NULL,NULL,0);
    if(size>len){CertFreeCertificateContext(c);return ERROR_INSUFFICIENT_BUFFER;}
    CertGetNameStringW(c,CERT_NAME_EMAIL_TYPE,0,NULL,email,len);
    *flags=flags_for(c);CertFreeCertificateContext(c);return 0;
}
typedef void (*cert_cb)(const BYTE*,DWORD,void*);
DWORD sm_list(cert_cb cb,void *ctx) {
    HCERTSTORE h=CertOpenSystemStoreW(0,L"MY");if(!h)return failure();
    PCCERT_CONTEXT c=NULL;
    while((c=CertEnumCertificatesInStore(h,c))!=NULL) if(flags_for(c)&4)cb(c->pbCertEncoded,c->cbCertEncoded,ctx);
    CertCloseStore(h,0);return 0;
}
DWORD sm_import_own(const WCHAR *path){
    HCERTSTORE h=CertOpenSystemStoreW(0,L"MY");if(!h)return failure();
    CRYPTUI_WIZ_IMPORT_SRC_INFO input={0};input.dwSize=sizeof(input);input.dwSubjectChoice=CRYPTUI_WIZ_IMPORT_SUBJECT_FILE;input.pwszFileName=path;
    BOOL ok=CryptUIWizImport(CRYPTUI_WIZ_IMPORT_NO_CHANGE_DEST_STORE|CRYPTUI_WIZ_IMPORT_TO_CURRENTUSER,NULL,L"Sioni Mail Studio · S/MIME",&input,h);
    DWORD err=ok?0:failure();CertCloseStore(h,0);return err;
}
DWORD sm_sign(const BYTE *cert,DWORD cn,const BYTE *data,DWORD dn,SioniBytes *out){
    DWORD rc=ERROR_NOT_FOUND,n=0;HCERTSTORE h=CertOpenSystemStoreW(0,L"MY");if(!h)return failure();
    PCCERT_CONTEXT c=NULL;
    while((c=CertEnumCertificatesInStore(h,c))!=NULL){
        if(c->cbCertEncoded!=cn || memcmp(c->pbCertEncoded,cert,cn))continue;
        if((flags_for(c)&5)!=5){rc=ERROR_INVALID_DATA;break;}
        CRYPT_SIGN_MESSAGE_PARA p={0};p.cbSize=sizeof(p);p.dwMsgEncodingType=ENC;p.pSigningCert=c;
        p.HashAlgorithm.pszObjId=(LPSTR)szOID_NIST_sha256;p.cMsgCert=1;p.rgpMsgCert=&c;
        BOOL ok=CryptSignMessage(&p,FALSE,1,&data,&dn,NULL,&n) && alloc_result(out,n) && CryptSignMessage(&p,FALSE,1,&data,&dn,out->p,&out->n);
        rc=ok?0:failure();break;
    }
    if(c)CertFreeCertificateContext(c);CertCloseStore(h,0);return rc;
}
DWORD sm_encrypt(const SioniBytes *certs,DWORD count,const BYTE *data,DWORD dn,SioniBytes *out){
    if(!count || count>1024)return ERROR_INVALID_PARAMETER;
    PCCERT_CONTEXT *c=(PCCERT_CONTEXT*)calloc(count,sizeof(*c));if(!c)return ERROR_OUTOFMEMORY;
    DWORD i,n=0,rc=ERROR_INVALID_DATA; HCRYPTPROV provider=0;
    for(i=0;i<count;i++){
        c[i]=CertCreateCertificateContext(ENC,certs[i].p,certs[i].n);if(!c[i] || !(flags_for(c[i])&2))goto done;
    }
    CRYPT_ENCRYPT_MESSAGE_PARA p;memset(&p,0,sizeof(p));p.cbSize=sizeof(p);p.dwMsgEncodingType=ENC;p.ContentEncryptionAlgorithm.pszObjId=(LPSTR)szOID_NIST_AES256_CBC;
    if(!CryptAcquireContextW(&provider,NULL,MS_ENH_RSA_AES_PROV_W,PROV_RSA_AES,CRYPT_VERIFYCONTEXT)){rc=failure();goto done;}
    p.hCryptProv=provider;
    rc=(CryptEncryptMessage(&p,count,c,data,dn,NULL,&n) && alloc_result(out,n) && CryptEncryptMessage(&p,count,c,data,dn,out->p,&out->n))?0:failure();
done:
    if(provider)CryptReleaseContext(provider,0);
    for(i=0;i<count;i++)if(c[i])CertFreeCertificateContext(c[i]);free(c);return rc;
}
DWORD sm_decrypt(const BYTE *data,DWORD dn,SioniBytes *out){
    HCERTSTORE h=CertOpenSystemStoreW(0,L"MY");if(!h)return failure();
    CRYPT_DECRYPT_MESSAGE_PARA p={0};p.cbSize=sizeof(p);p.dwMsgAndCertEncodingType=ENC;p.cCertStore=1;p.rghCertStore=&h;
    DWORD n=0;BOOL ok=CryptDecryptMessage(&p,data,dn,NULL,&n,NULL) && alloc_result(out,n) && CryptDecryptMessage(&p,data,dn,out->p,&out->n,NULL);
    DWORD rc=ok?0:failure();CertCloseStore(h,0);return rc;
}
/* Verify the authenticated messageDigest against the actual MIME bytes as well
   as asking the provider to check the signer's signature. */
static BOOL content_digest(const BYTE *sig,DWORD sn,const BYTE *content,DWORD size,BOOL detached) {
    HCRYPTMSG msg=CryptMsgOpenToDecode(ENC,0,0,0,NULL,NULL);
    if(!msg)return FALSE;
    DWORD cb=0; BOOL matched=FALSE;
    PCMSG_SIGNER_INFO si=NULL; HCRYPTPROV provider=0; HCRYPTHASH hash=0;
    if(!CryptMsgUpdate(msg,sig,sn,TRUE) || !CryptMsgGetParam(msg,CMSG_SIGNER_INFO_PARAM,0,NULL,&cb) || cb>MAX_CMS)goto done;
    si=(PCMSG_SIGNER_INFO)malloc(cb);
    if(!si || !CryptMsgGetParam(msg,CMSG_SIGNER_INFO_PARAM,0,si,&cb) || !si->HashAlgorithm.pszObjId)goto done;
    ALG_ID algorithm=0;
    if(!strcmp(si->HashAlgorithm.pszObjId,szOID_NIST_sha256))algorithm=CALG_SHA_256;
    else if(!strcmp(si->HashAlgorithm.pszObjId,szOID_NIST_sha384))algorithm=CALG_SHA_384;
    else if(!strcmp(si->HashAlgorithm.pszObjId,szOID_NIST_sha512))algorithm=CALG_SHA_512;
    else goto done;
    if(!si->AuthAttrs.cAttr){matched=!detached;goto done;}
    if(!CryptAcquireContextW(&provider,NULL,NULL,PROV_RSA_AES,CRYPT_VERIFYCONTEXT) || !CryptCreateHash(provider,algorithm,0,0,&hash) || !CryptHashData(hash,content,size,0))goto done;
    BYTE computed[64];DWORD hn=sizeof(computed),seen=0;
    if(!CryptGetHashParam(hash,HP_HASHVAL,computed,&hn,0))goto done;
    for(DWORD i=0;i<si->AuthAttrs.cAttr;i++){
        PCRYPT_ATTRIBUTE a=&si->AuthAttrs.rgAttr[i];
        if(strcmp(a->pszObjId,szOID_RSA_messageDigest))continue;
        seen++;
        if(a->cValue!=1)goto done;
        PCRYPT_ATTR_BLOB v=&a->rgValue[0];
        /* DER OCTET STRING; supported SHA-2 digests all use short-form lengths. */
        if(v->cbData!=2+hn || v->pbData[0]!=0x04 || v->pbData[1]!=hn || memcmp(computed,v->pbData+2,hn))goto done;
    }
    matched=seen==1;
done:
    if(hash)CryptDestroyHash(hash);if(provider)CryptReleaseContext(provider,0);
    free(si);CryptMsgClose(msg);return matched;
}
DWORD sm_verify(const BYTE *sig,DWORD sn,const BYTE *detached,DWORD dn,SioniBytes *out,SioniBytes *cert,DWORD *chain){
    CRYPT_VERIFY_MESSAGE_PARA p={0};p.cbSize=sizeof(p);p.dwMsgAndCertEncodingType=ENC;
    PCCERT_CONTEXT signer=NULL;DWORD n=0; BOOL ok;
    if(CryptGetMessageSignerCount(ENC,sig,sn)!=1)return CRYPT_E_NO_SIGNER;
    if(detached)ok=CryptVerifyDetachedMessageSignature(&p,0,sig,sn,1,&detached,&dn,&signer);
    else ok=CryptVerifyMessageSignature(&p,0,sig,sn,NULL,&n,NULL) && alloc_result(out,n) && CryptVerifyMessageSignature(&p,0,sig,sn,out->p,&out->n,&signer);
    if(ok && (!signer || !content_digest(sig,sn,detached?detached:out->p,detached?dn:out->n,detached!=NULL))) {
        if(signer)CertFreeCertificateContext(signer);return NTE_BAD_SIGNATURE;
    }
    if(ok){*chain=trusted(signer) && (flags_for(signer)&1);ok=copy_cert(signer,cert);}
    DWORD rc=ok?0:failure();if(signer)CertFreeCertificateContext(signer);return rc;
}
