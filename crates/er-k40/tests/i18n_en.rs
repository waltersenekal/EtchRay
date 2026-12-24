//! K40 error messages use English by default, with Spanish still available via `with_locale`.

use er_k40::session::SessionError;
use er_k40::status::Status;
use er_k40::transport::TransportError;
use er_k40_i18n::{Locale, with_locale};

#[test]
fn k40_errors_are_english_by_default_and_spanish_on_request() {
    let e = SessionError::LowPower.to_string();
    assert!(
        e.starts_with("the board reports insufficient power (239)"),
        "{e}"
    );
    let e = SessionError::Busy(Status::Busy).to_string();
    assert_eq!(e, "the board is not idle (busy (238))");
    let e = SessionError::Timeout {
        what: "placa lista",
    }
    .to_string();
    assert_eq!(e, "no response from the board (board ready)");
    assert_eq!(
        TransportError::Disconnected.to_string(),
        "the board was disconnected from the USB"
    );
    assert_eq!(
        Status::LowPower.describe().split(':').next().unwrap(),
        "insufficient power (239)"
    );
    with_locale(Locale::Es, || {
        assert_eq!(
            SessionError::LowPower
                .to_string()
                .split(':')
                .next()
                .unwrap(),
            "la placa informa energía insuficiente (239)"
        );
    });
}
