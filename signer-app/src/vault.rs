//! `seal` and `open` block until the user answers the unlock prompt.

use jni::{
    JNIEnv, JavaVM,
    objects::{JByteArray, JObject, JString, JThrowable},
};
use zeroize::Zeroizing;

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error(transparent)]
    Jni(#[from] jni::errors::Error),
    #[error("{0}")]
    Android(String),
}

pub fn has_seed() -> Result<bool, VaultError> {
    with_activity(|env, activity| env.call_method(activity, "hasSeed", "()Z", &[])?.z())
}

pub fn seal(entropy: &[u8]) -> Result<(), VaultError> {
    with_activity(|env, activity| {
        let entropy = env.byte_array_from_slice(entropy)?;
        env.call_method(activity, "sealSeed", "([B)V", &[(&entropy).into()])?
            .v()
    })
}

pub fn open() -> Result<Zeroizing<Vec<u8>>, VaultError> {
    with_activity(|env, activity| {
        let array = env.call_method(activity, "openSeed", "()[B", &[])?.l()?;
        let array = JByteArray::from(array);
        let entropy = Zeroizing::new(env.convert_byte_array(&array)?);
        env.set_byte_array_region(&array, 0, &vec![0; entropy.len()])?;
        Ok(entropy)
    })
}

fn with_activity<T>(
    action: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<T>,
) -> Result<T, VaultError> {
    let context = ndk_context::android_context();
    // SAFETY: Dioxus sets both pointers to the running VM and activity before `main`.
    let vm = unsafe { JavaVM::from_raw(context.vm().cast()) }?;
    let activity = unsafe { JObject::from_raw(context.context().cast()) };
    let mut env = vm.attach_current_thread()?;
    action(&mut env, &activity).map_err(|error| match error {
        jni::errors::Error::JavaException => exception(&mut env).unwrap_or_else(VaultError::Jni),
        error => VaultError::Jni(error),
    })
}

fn exception(env: &mut JNIEnv) -> jni::errors::Result<VaultError> {
    let thrown: JThrowable = env.exception_occurred()?;
    env.exception_clear()?;
    let text = env
        .call_method(&thrown, "getMessage", "()Ljava/lang/String;", &[])?
        .l()?;
    Ok(VaultError::Android(
        env.get_string(&JString::from(text))?.into(),
    ))
}
