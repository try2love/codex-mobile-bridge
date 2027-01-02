#include <algorithm>
#include <napi/native_api.h>
#include <asset/asset_api.h>
#include <array>
#include <cstring>
#include <fstream>
#include <iterator>
#include <mutex>
#include <string>

extern "C" char *cmb_cloud_call_sealed(const char *, const char *, const uint8_t *, size_t);
extern "C" char *cmb_voice_call(const char *, const char *);
extern "C" uint8_t *cmb_voice_render(const char *, const char *, size_t *);
extern "C" void cmb_voice_free(uint8_t *, size_t);
extern "C" void cmb_cloud_free(char *);
extern "C" void cmb_cloud_network_changed();
extern "C" char *cmb_cloud_diagnostics();
extern "C" void cmb_cloud_diagnostics_enable(int);
static std::mutex management;
static constexpr size_t MAX_INPUT = 256 * 1024;
static Asset_Attr Blob(uint32_t tag, uint8_t *data, size_t size) {
    Asset_Attr attr {}; attr.tag = tag; attr.value.blob = {static_cast<uint32_t>(size), data}; return attr;
}
static Asset_Attr Number(uint32_t tag, uint32_t value) {
    Asset_Attr attr {}; attr.tag = tag; attr.value.u32 = value; return attr;
}
static bool VaultKey(std::array<uint8_t, 32> &key) {
    char alias[] = "bridge-cloud-vault-key-v1";
    Asset_Attr query[] = {Blob(ASSET_TAG_ALIAS, reinterpret_cast<uint8_t *>(alias), strlen(alias)), Number(ASSET_TAG_RETURN_TYPE, ASSET_RETURN_ALL)};
    Asset_ResultSet result {};
    int status = OH_Asset_Query(query, 2, &result);
    if (status == ASSET_SUCCESS) {
        Asset_Attr *secret = result.count == 1 ? OH_Asset_ParseAttr(&result.results[0], ASSET_TAG_SECRET) : nullptr;
        bool valid = secret && secret->value.blob.size == key.size();
        if (valid) { memcpy(key.data(), secret->value.blob.data, key.size()); }
        OH_Asset_FreeResultSet(&result); return valid;
    }
    if (status != ASSET_NOT_FOUND) { return false; }
    std::ifstream random("/dev/urandom", std::ios::binary); random.read(reinterpret_cast<char *>(key.data()), key.size());
    if (!random) { return false; }
    Asset_Attr add[] = {query[0], Blob(ASSET_TAG_SECRET, key.data(), key.size()),
        Number(ASSET_TAG_ACCESSIBILITY, ASSET_ACCESSIBILITY_DEVICE_UNLOCKED),
        Number(ASSET_TAG_SYNC_TYPE, ASSET_SYNC_TYPE_NEVER), Number(ASSET_TAG_CONFLICT_RESOLUTION, ASSET_CONFLICT_THROW_ERROR)};
    return OH_Asset_Add(add, 5) == ASSET_SUCCESS;
}
struct Call {
    napi_async_work work = nullptr;
    napi_deferred deferred = nullptr;
    bool voice = false;
    bool render = false;
    uint8_t *audio = nullptr;
    size_t length = 0;
    std::string input, path, output;
};
static void Execute(napi_env, void *data) {
    auto *call = static_cast<Call *>(data);
    if (call->voice) {
        if (call->render) {
            call->audio = cmb_voice_render(call->input.c_str(), call->path.c_str(), &call->length);
        } else {
            char *result = cmb_voice_call(call->input.c_str(), call->path.c_str());
            if (result) { call->output = result; cmb_cloud_free(result); }
        }
        std::fill(call->input.begin(), call->input.end(), '\0');
        call->input.clear();
        return;
    }
    std::lock_guard<std::mutex> lock(management);
    std::array<uint8_t, 32> key {};
    if (VaultKey(key)) {
        char *result = cmb_cloud_call_sealed(call->input.c_str(), call->path.c_str(), key.data(), key.size());
        if (result) { call->output = result; cmb_cloud_free(result); }
    }
    volatile uint8_t *secret = key.data(); for (size_t i = 0; i < key.size(); ++i) { secret[i] = 0; }
    std::fill(call->input.begin(), call->input.end(), '\0'); call->input.clear();
}
static void Complete(napi_env env, napi_status status, void *data) {
    auto *call = static_cast<Call *>(data);
    napi_value value;
    void *bytes = nullptr;
    if (status == napi_ok && call->audio &&
        napi_create_arraybuffer(env, call->length, &bytes, &value) == napi_ok) {
        memcpy(bytes, call->audio, call->length);
        napi_resolve_deferred(env, call->deferred, value);
    } else if (status == napi_ok && !call->output.empty()) {
        napi_create_string_utf8(env, call->output.data(), call->output.size(), &value);
        napi_resolve_deferred(env, call->deferred, value);
    } else {
        napi_value message; napi_create_string_utf8(env, call->voice ? "Voice unavailable" : "Cloud login storage unavailable", NAPI_AUTO_LENGTH, &message);
        napi_create_error(env, nullptr, message, &value); napi_reject_deferred(env, call->deferred, value);
    }
    if (call->audio) cmb_voice_free(call->audio, call->length);
    napi_delete_async_work(env, call->work); delete call;
}
static bool String(napi_env env, napi_value input, std::string &value, size_t limit) {
    napi_valuetype type; size_t size;
    if (napi_typeof(env, input, &type) != napi_ok || type != napi_string ||
        napi_get_value_string_utf8(env, input, nullptr, 0, &size) != napi_ok || size > limit) { return false; }
    value.resize(size + 1); size_t copied;
    if (napi_get_value_string_utf8(env, input, value.data(), value.size(), &copied) != napi_ok) { return false; }
    value.resize(copied); return value.find('\0') == std::string::npos;
}
static napi_value Begin(napi_env env, napi_callback_info info, bool voice, bool render = false) {
    size_t argc = 2; napi_value args[2];
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    auto *call = new Call();
    call->voice = voice;
    call->render = render;
    if (argc != 2 || !String(env, args[0], call->input, voice ? 2561024 : MAX_INPUT) || !String(env, args[1], call->path, 4096) || call->path.empty() || call->path.front() != '/') {
        delete call; napi_throw_type_error(env, nullptr, "Invalid native cloud command"); return nullptr;
    }
    napi_value promise, name;
    napi_create_promise(env, &call->deferred, &promise);
    napi_create_string_utf8(env, voice ? "BridgeVoice" : "BridgeCloud", NAPI_AUTO_LENGTH, &name);
    if (napi_create_async_work(env, nullptr, name, Execute, Complete, call, &call->work) != napi_ok || napi_queue_async_work(env, call->work) != napi_ok) {
        if (call->work) { napi_delete_async_work(env, call->work); }
        napi_reject_deferred(env, call->deferred, name); delete call;
    }
    return promise;
}
static napi_value Run(napi_env env, napi_callback_info info) { return Begin(env, info, false); }
static napi_value RunVoice(napi_env env, napi_callback_info info) { return Begin(env, info, true); }
static napi_value RenderVoice(napi_env env, napi_callback_info info) { return Begin(env, info, true, true); }
static napi_value NetworkChanged(napi_env env, napi_callback_info) {
    cmb_cloud_network_changed(); napi_value value; napi_get_undefined(env, &value); return value;
}
static napi_value Diagnostics(napi_env env, napi_callback_info) {
    char *text = cmb_cloud_diagnostics(); napi_value value;
    napi_create_string_utf8(env, text ? text : "[]", NAPI_AUTO_LENGTH, &value);
    if (text) { cmb_cloud_free(text); } return value;
}
static napi_value DiagnosticsEnable(napi_env env, napi_callback_info info) {
    size_t argc = 1; napi_value argument; bool enabled = false;
    napi_get_cb_info(env, info, &argc, &argument, nullptr, nullptr);
    if (argc == 1) { napi_get_value_bool(env, argument, &enabled); }
    cmb_cloud_diagnostics_enable(enabled ? 1 : 0);
    napi_value value; napi_get_undefined(env, &value); return value;
}
static napi_value Initialize(napi_env env, napi_value exports) {
    napi_property_descriptor methods[] = {
        {"runVoice", nullptr, RunVoice, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"renderVoice", nullptr, RenderVoice, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"run", nullptr, Run, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"networkChanged", nullptr, NetworkChanged, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"diagnostics", nullptr, Diagnostics, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"diagnosticsEnable", nullptr, DiagnosticsEnable, nullptr, nullptr, nullptr, napi_default, nullptr}
    };
    napi_define_properties(env, exports, std::size(methods), methods); return exports;
}
static napi_module module = {1, 0, nullptr, Initialize, "bridge_cloud", nullptr, {0}};
extern "C" __attribute__((constructor)) void RegisterBridgeCloud() { napi_module_register(&module); }
