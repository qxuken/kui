//! Core Audio can deliver silence while permission is pending or denied.
//! Resolve permission on the opening thread before starting capture.

use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use objc2::{class, msg_send, rc::autoreleasepool, runtime::Bool};
use objc2_foundation::{NSBundle, NSString, ns_string};

use super::{Error, ErrorKind};

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeAudio: &'static NSString;
}

// AVAuthorizationStatus in AVCaptureDevice.h is an NSInteger.
const NOT_DETERMINED: isize = 0;
const AUTHORIZED: isize = 3;

pub(super) fn authorize() -> Result<(), Error> {
    autoreleasepool(|_| {
        // macOS terminates a host that requests access without a purpose
        // string. Native callers can supply their own bundle or linked plist.
        let purpose = NSBundle::mainBundle()
            .objectForInfoDictionaryKey(ns_string!("NSMicrophoneUsageDescription"));
        if purpose
            .as_deref()
            .and_then(|value| value.downcast_ref::<NSString>())
            .is_none_or(|s| s.length() == 0)
        {
            return Err(Error::with_message(
                ErrorKind::PermissionDenied,
                "Microphone access requires NSMicrophoneUsageDescription in Info.plist",
            ));
        }

        // SAFETY: AVFoundation exports this constant NSString. Both class
        // methods accept it as their AVMediaType argument.
        let media = unsafe { AVMediaTypeAudio };
        let device = class!(AVCaptureDevice);
        let status: isize = unsafe { msg_send![device, authorizationStatusForMediaType: media] };
        check(status, Duration::from_secs(60), |tx| {
            let reply = RcBlock::new(move |granted: Bool| {
                // The prompt can outlive the wait.
                let _ = tx.send(granted.as_bool());
            });
            // SAFETY: AVFoundation copies the void (^)(BOOL) block. Its
            // only capture is an owned sender usable on any dispatch queue.
            let _: () = unsafe {
                msg_send![device, requestAccessForMediaType: media, completionHandler: &*reply]
            };
        })
    })
}

fn check(
    status: isize,
    timeout: Duration,
    request: impl FnOnce(mpsc::Sender<bool>),
) -> Result<(), Error> {
    let granted = match status {
        AUTHORIZED => true,
        NOT_DETERMINED => {
            let (tx, rx) = mpsc::channel();
            request(tx);
            rx.recv_timeout(timeout).map_err(|_| {
                Error::with_message(ErrorKind::BackendError, "No response to microphone request")
            })?
        }
        _ => false, // Restricted or denied.
    };
    if granted {
        Ok(())
    } else {
        Err(Error::with_message(
            ErrorKind::PermissionDenied,
            "Microphone access denied. Check Privacy & Security in System Settings.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settled_permission_never_prompts() {
        let unexpected = |_| panic!("unexpected microphone prompt");
        for status in [1, 2] {
            let err = check(status, Duration::ZERO, unexpected).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::PermissionDenied);
        }
        check(AUTHORIZED, Duration::ZERO, unexpected).unwrap();
    }

    #[test]
    fn first_request_distinguishes_denial_from_a_late_reply() {
        let request = |granted| {
            check(NOT_DETERMINED, Duration::ZERO, |tx| {
                tx.send(granted).unwrap()
            })
        };
        request(true).unwrap();
        let err = request(false).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::PermissionDenied);

        let mut late = None;
        let err = check(NOT_DETERMINED, Duration::ZERO, |tx| late = Some(tx)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::BackendError);
        assert!(late.unwrap().send(true).is_err());
    }
}
