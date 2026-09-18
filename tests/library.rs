//! Public API integration tests.

#[test]
fn exposes_the_package_name() {
    assert_eq!(rstmux::package_name(), env!("CARGO_PKG_NAME"));
}
