#include <jni.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
typedef int32_t (*save_fn)(const char*,void*);
extern char *cmb_cloud_call(const char*,const char*,save_fn,void*);
extern void cmb_cloud_free(char*);
extern void cmb_cloud_network_changed(void);
JNIEXPORT void JNICALL Java_io_github_try2love_codexbridge_CloudNative_networkChangedNative
(JNIEnv *env,jobject owner){
    (void)env;(void)owner;cmb_cloud_network_changed();
}
extern void cmb_cloud_diagnostics_enable(int32_t);
extern char *cmb_cloud_diagnostics(void);
JNIEXPORT void JNICALL Java_io_github_try2love_codexbridge_CloudNative_enableDiagnosticsNative
(JNIEnv *env,jobject owner,jboolean enabled){
    (void)env;(void)owner;cmb_cloud_diagnostics_enable(enabled?1:0);
}
JNIEXPORT jstring JNICALL Java_io_github_try2love_codexbridge_CloudNative_diagnosticsNative
(JNIEnv *env,jobject owner){
    (void)owner;char *value=cmb_cloud_diagnostics();
    if(!value)return NULL;
    jstring result=(*env)->NewStringUTF(env,value);cmb_cloud_free(value);return result;
}
struct call_context { JNIEnv *env; jobject owner; jmethodID save; };
static int32_t save_state(const char *text, void *opaque){
    struct call_context *ctx=opaque; JNIEnv *env=ctx->env;
    size_t n=strlen(text);
    if(n>4*1024*1024)return 0;
    jbyteArray bytes=(*env)->NewByteArray(env,(jsize)n);
    if(!bytes)return 0;
    (*env)->SetByteArrayRegion(env,bytes,0,(jsize)n,(const jbyte*)text);
    jboolean saved=(*env)->CallBooleanMethod(env,ctx->owner,ctx->save,bytes);
    (*env)->DeleteLocalRef(env,bytes);
    return (*env)->ExceptionCheck(env)?0:saved;
}
static char *text_bytes(JNIEnv *env,jbyteArray bytes){
    jsize n=(*env)->GetArrayLength(env,bytes);
    if(n>4*1024*1024)return NULL;
    char *s=calloc(1,(size_t)n+1);
    if(s)(*env)->GetByteArrayRegion(env,bytes,0,n,(jbyte*)s);
    return s;
}
extern char *cmb_voice_call(const char*, const char*);
extern uint8_t *cmb_voice_render(const char*, const char*, size_t*);
extern void cmb_voice_free(uint8_t*, size_t);
JNIEXPORT jbyteArray JNICALL Java_io_github_try2love_codexbridge_VoiceModel_invoke
(JNIEnv *env, jclass cls, jbyteArray request, jbyteArray directory, jboolean audio) {
    (void)cls;
    if (!request || !directory) return NULL;
    char *cmd = text_bytes(env, request), *dir = text_bytes(env, directory);
    size_t size = 0;
    char *result = NULL;
    if (cmd && dir) {
        if (audio) result = (char*)cmb_voice_render(cmd, dir, &size);
        else result = cmb_voice_call(cmd, dir);
    }
    if (cmd) { memset(cmd, 0, strlen(cmd)); free(cmd); }
    free(dir);
    if (!result) return NULL;
    if (!audio) size = strlen(result);
    jbyteArray output = (*env)->NewByteArray(env, (jsize)size);
    if (output) (*env)->SetByteArrayRegion(env, output, 0, (jsize)size, (const jbyte*)result);
    if (audio) cmb_voice_free((uint8_t*)result, size);
    else cmb_cloud_free(result);
    return output;
}
JNIEXPORT jbyteArray JNICALL Java_io_github_try2love_codexbridge_CloudNative_dispatch
(JNIEnv *env,jobject owner,jbyteArray request,jbyteArray state){
    struct call_context ctx={env,owner,(*env)->GetMethodID(env,(*env)->GetObjectClass(env,owner),"saveState","([B)Z")};
    if(!ctx.save)return NULL;
    char *cmd=text_bytes(env,request),*vault=text_bytes(env,state);
    char *answer=(cmd&&vault)?cmb_cloud_call(cmd,vault,save_state,&ctx):NULL;
    if(cmd){memset(cmd,0,strlen(cmd));free(cmd);}if(vault){memset(vault,0,strlen(vault));free(vault);}
    if(!answer)return NULL;
    size_t n=strlen(answer);jbyteArray output=(*env)->NewByteArray(env,(jsize)n);
    if(output)(*env)->SetByteArrayRegion(env,output,0,(jsize)n,(const jbyte*)answer);
    cmb_cloud_free(answer);return output;
}
