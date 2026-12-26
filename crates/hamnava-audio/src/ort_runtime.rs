use crate::AudioError;

/// Checks the linked runtime before ort initializes its non-null global API table.
pub fn check_runtime() -> Result<(), AudioError> {
    check_api_with(linked_api::supports)
}

fn check_api_with(supports: impl FnOnce(u32) -> bool) -> Result<(), AudioError> {
    if supports(ort_sys::ORT_API_VERSION) {
        Ok(())
    } else {
        Err(AudioError::RuntimeIncompatible)
    }
}

// ort::api() asserts on an unsupported API; querying the stable base first avoids it.
#[allow(unsafe_code)]
mod linked_api {
    pub(super) fn supports(version: u32) -> bool {
        // SAFETY: the linked ONNX Runtime exports a process-lifetime OrtApiBase with
        // a stable layout across API versions. as_ref handles a null base safely.
        let base = unsafe { ort_sys::OrtGetApiBase().as_ref() };
        supports_base(base, version)
    }

    pub(super) fn supports_base(base: Option<&ort_sys::OrtApiBase>, version: u32) -> bool {
        let Some(base) = base else {
            return false;
        };
        let Some(get_api) = base.GetApi else {
            return false;
        };
        // SAFETY: GetApi is the base's ABI-correct version negotiation function.
        // An unsupported version returns null; the returned table is never dereferenced.
        unsafe { !get_api(version).is_null() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AudioError;

    #[test]
    fn incompatible_runtime_returns_a_setup_error_without_poisoning_future_attempts() {
        for _ in 0..2 {
            let result = check_api_with(|version| {
                assert_eq!(version, 18);
                false // The reported 1.17.1 runtime cannot supply API 18.
            });
            assert!(matches!(result, Err(AudioError::RuntimeIncompatible)));
        }
    }

    #[test]
    fn accepts_api18_from_a_compatible_or_newer_runtime() {
        assert!(check_api_with(|version| version == 18).is_ok());
    }

    #[test]
    fn missing_base_or_negotiation_function_fails_closed() {
        assert!(!linked_api::supports_base(None, 18));
        let base = ort_sys::OrtApiBase {
            GetApi: None,
            GetVersionString: None,
        };
        assert!(!linked_api::supports_base(Some(&base), 18));
    }

    #[cfg(not(all(target_arch = "x86", target_os = "windows")))]
    #[test]
    fn legacy_c_api_base_returns_a_typed_error_not_a_null_table_assertion() {
        extern "C" fn unsupported(_: u32) -> *const ort_sys::OrtApi {
            std::ptr::null()
        }
        let base = ort_sys::OrtApiBase {
            GetApi: Some(unsupported),
            GetVersionString: None,
        };
        assert!(matches!(
            check_api_with(|version| linked_api::supports_base(Some(&base), version)),
            Err(AudioError::RuntimeIncompatible)
        ));
    }

    #[test]
    fn actual_linked_runtime_supplies_the_required_api() {
        check_runtime().unwrap();
    }
}
