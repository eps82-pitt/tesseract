mod common;

use common::run;
use services::http::{Request, fetch};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

/// Answers one request with `reply` and gives back what was asked.
fn serve(reply: &'static str) -> (String, std::thread::JoinHandle<String>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/models", server.local_addr().unwrap());
    (url, std::thread::spawn(move || {
        let (mut client, _) = server.accept().unwrap();
        let (mut asked, mut part) = (String::new(), [0; 1024]);
        while !asked.contains("\r\n\r\n") {
            let size = client.read(&mut part).unwrap();
            asked.push_str(&String::from_utf8_lossy(&part[..size]));
        }
        client.write_all(reply.as_bytes()).unwrap();
        if reply.is_empty() {
            std::thread::sleep(Duration::from_millis(800));
        }
        asked.to_lowercase()
    }))
}
fn request(url: String, timeout: u64) -> Request {
    Request { url, headers: vec![("Authorization", "Bearer made-up".into())], timeout: Duration::from_millis(timeout), private: true }
}

#[test]
fn answers_come_with_their_status_and_body() {
    let (url, server) = serve("HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n{\"data\":1}");
    let res = run(fetch()(request(url, 5000))).unwrap();
    assert!(res.ok());
    assert_eq!(run(res.json()).unwrap()["data"], 1);
    assert!(server.join().unwrap().contains("authorization: bearer made-up"));
    let (url, _server) = serve("HTTP/1.1 401 No\r\nContent-Length: 0\r\n\r\n");
    assert_eq!(run(fetch()(request(url, 5000))).unwrap().status, 401);
}

#[test]
fn a_request_with_a_key_is_never_sent_elsewhere_and_never_hangs() {
    let (url, _server) = serve("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/\r\nContent-Length: 0\r\n\r\n");
    assert_eq!(run(fetch()(request(url, 5000))).unwrap().status, 302);
    let (url, _server) = serve("");
    let error = run(fetch()(request(url, 200))).err().unwrap();
    assert!(!error.contains("made-up"));
}
