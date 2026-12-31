//! JNI side of `Native.kt`: everything goes through JSON strings except the sound.

use jni::objects::{GlobalRef, JClass, JFloatArray, JObject, JString, JValue};
use jni::sys::{jboolean, jint, jstring};
use jni::{JNIEnv, JavaVM};
use serde_json::{json, Value};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use translator_core::app::App;
use translator_core::logging;

static APP: OnceLock<Arc<App>> = OnceLock::new();

fn text(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(String::from).unwrap_or_default()
}

fn send(vm: &JavaVM, sink: &GlobalRef, e: &Value) {
    // threads of the core stay attached: most of them live as long as the app
    let Ok(mut env) = vm.attach_current_thread_permanently() else { return };
    let _ = env.with_local_frame(4, |env| -> jni::errors::Result<()> {
        let s = env.new_string(e.to_string())?;
        env.call_method(sink, "onEvent", "(Ljava/lang/String;)V", &[JValue::Object(&s)])?;
        Ok(())
    });
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
}

/// Safe to call more than once: later calls change nothing.
#[no_mangle]
pub extern "system" fn Java_ltd_pion_audiotranslator_Native_init(mut env: JNIEnv, _: JClass, dir: JString, version: JString, utc_offset_minutes: jint, sink: JObject) {
    let (dir, version) = (text(&mut env, &dir), text(&mut env, &version));
    let (Ok(vm), Ok(sink)) = (env.get_java_vm(), env.new_global_ref(sink)) else { return };
    logging::UTC_OFFSET.store(utc_offset_minutes, Ordering::Relaxed);
    let dir = Path::new(&dir);
    logging::init(&dir.join("logs"), &format!("Audio Translator {version}"));
    APP.get_or_init(|| App::new(dir, move |e| send(&vm, &sink, &e)));
}

/// `{"ok": value}`, `{"error": text}`, or `{}` when the core has no such method.
#[no_mangle]
pub extern "system" fn Java_ltd_pion_audiotranslator_Native_call(mut env: JNIEnv, _: JClass, method: JString, args: JString) -> jstring {
    let (method, args) = (text(&mut env, &method), text(&mut env, &args));
    let args = serde_json::from_str(&args).unwrap_or(Value::Null);
    let r = catch_unwind(AssertUnwindSafe(|| APP.get().and_then(|a| a.call(&method, &args))));
    let v = match r {
        Ok(Some(Ok(v))) => json!({ "ok": v }),
        Ok(Some(Err(e))) => json!({ "error": e }),
        Ok(None) => json!({}),
        Err(_) => json!({ "error": "crash" }),
    };
    env.new_string(v.to_string()).map_or(std::ptr::null_mut(), JString::into_raw)
}

/// Mono 16 kHz sound.
#[no_mangle]
pub extern "system" fn Java_ltd_pion_audiotranslator_Native_push(env: JNIEnv, _: JClass, pcm: JFloatArray, n: jint) {
    let mut v = vec![0f32; n.max(0) as usize];
    if env.get_float_array_region(&pcm, 0, &mut v).is_ok() {
        let _ = catch_unwind(AssertUnwindSafe(|| APP.get().map(|a| a.push(v))));
    }
}

#[no_mangle]
pub extern "system" fn Java_ltd_pion_audiotranslator_Native_dictate(env: JNIEnv, _: JClass, pcm: JFloatArray, n: jint) {
    let mut v = vec![0f32; n.max(0) as usize];
    if env.get_float_array_region(&pcm, 0, &mut v).is_ok() {
        let _ = catch_unwind(AssertUnwindSafe(|| APP.get().map(|a| a.dictation.push(v))));
    }
}

#[no_mangle]
pub extern "system" fn Java_ltd_pion_audiotranslator_Native_sourceChanged(_: JNIEnv, _: JClass) {
    let _ = catch_unwind(AssertUnwindSafe(|| APP.get().map(|a| a.source_changed())));
}

#[no_mangle]
pub extern "system" fn Java_ltd_pion_audiotranslator_Native_setSpeaking(_: JNIEnv, _: JClass, on: jboolean) {
    let _ = catch_unwind(AssertUnwindSafe(|| APP.get().map(|a| a.set_speaking(on != 0))));
}

#[no_mangle]
pub extern "system" fn Java_ltd_pion_audiotranslator_Native_setMetered(_: JNIEnv, _: JClass, metered: jboolean) {
    let _ = catch_unwind(AssertUnwindSafe(|| APP.get().map(|a| a.models.set_network(metered != 0, a.settings().unmetered_only))));
}

#[no_mangle]
pub extern "system" fn Java_ltd_pion_audiotranslator_Native_log(mut env: JNIEnv, _: JClass, level: jint, message: JString) {
    let level = match level {
        0 => log::Level::Error,
        1 => log::Level::Warn,
        _ => log::Level::Info,
    };
    log::log!(target: "translator::android", level, "{}", text(&mut env, &message));
}
