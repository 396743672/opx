//! Keep persistence isolated from the user's installation and other test binaries.
use opx_http::token;
use std::ffi::OsString;
use std::path::PathBuf;

struct TokenRoot {
    root: PathBuf,
    previous: Option<OsString>,
}

impl TokenRoot {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "opx-token-persistence-{}-{}",
            std::process::id(),
            token::generate()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let previous = std::env::var_os("OPX_APP_ROOT");
        std::env::set_var("OPX_APP_ROOT", &root);
        Self { root, previous }
    }
}

impl Drop for TokenRoot {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var("OPX_APP_ROOT", value),
            None => std::env::remove_var("OPX_APP_ROOT"),
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

// This binary contains one test, so OPX_APP_ROOT cannot race another test.
#[test]
fn first_generation_and_explicit_reset_persist_short_tokens_across_reloads() {
    let fixture = TokenRoot::new();
    let path = fixture.root.join("config").join("web-token");
    assert_eq!(token::load().unwrap(), None);

    let first = token::load_or_generate().unwrap();
    assert_eq!(first.len(), 10);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), first);
    assert_eq!(token::load_or_generate().unwrap(), first);

    // Existing legacy credentials remain stable until an explicit reset.
    let legacy = "0123456789abcdef".repeat(4);
    token::store(&legacy).unwrap();
    assert_eq!(token::load_or_generate().unwrap(), legacy);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), legacy);

    // Use the same generation + store sequence as reset_web_token_inner.
    let next = token::generate();
    token::store(&next).unwrap();
    assert_eq!(next.len(), 10);
    assert!(!token::verify(&legacy, &next));
    for _ in 0..3 {
        assert_eq!(token::load_or_generate().unwrap(), next);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), next);
    }
}
