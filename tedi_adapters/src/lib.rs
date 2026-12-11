#![feature(error_generic_member_access)]

pub mod clockify;
pub mod github;
pub mod home;

// reqwest is built without a bundled TLS provider; `Err` only means one is already installed
#[expect(
	deprecated,
	reason = "rustls deprecates its ring provider for lacking post-quantum kx; aws-lc-rs is banned here (no-aws-lc), and ring has no other constructor"
)]
pub(crate) fn client_builder() -> reqwest::ClientBuilder {
	rustls::crypto::ring::default_provider().install_default().ok();
	reqwest::Client::builder()
}
