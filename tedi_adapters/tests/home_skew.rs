//! A home a deploy apart from its client answers in a shape the client can't read: the client says which side is behind.

use tedi_adapters::home::{Home, HomeError};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

#[derive(Debug, serde::Deserialize)]
#[expect(dead_code, reason = "read only to fail")]
struct Account {
	scopes: Vec<Scope>,
}
#[derive(Debug, serde::Deserialize)]
#[expect(dead_code, reason = "read only to fail")]
struct Scope {
	repos: Vec<String>,
}

#[tokio::test]
async fn home_from_before_named_builds_is_behind() {
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
	let url = format!("http://{}", listener.local_addr().unwrap());
	let answering = async {
		let (mut stream, _) = listener.accept().await.unwrap();
		let mut request = [0; 4096];
		assert_ne!(stream.read(&mut request).await.unwrap(), 0, "asked something");
		let body = r#"{"scopes":[{"scope":"ev-quant","repos":7}]}"#;
		let response = format!(
			"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
			body.len()
		);
		stream.write_all(response.as_bytes()).await.unwrap();
	};
	let session = std::env::temp_dir().join("tedi-home-skew-no-session.json");
	let home = Home::new(&url, session, None);
	let (answer, ()) = tokio::join!(home.get::<Account>("account"), answering);
	let e = answer.unwrap_err();
	assert!(matches!(e, HomeError::Unreadable { .. }), "{e}");
	let told = e.to_string();
	assert!(told.contains("`scopes[0].repos`"), "{told}");
	assert!(told.contains("the home is behind"), "{told}");
}
