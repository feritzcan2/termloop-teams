use std::io::{Read, Write};
use std::time::Duration;

use serde_json::json;
use termloop_contract::current::METHODS;

use super::super::slack::tests::whole::House;

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.local_addr().unwrap().port()
}

/// The dashboard's page as a browser asks for it.
fn front_page(port: u16) -> String {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        stream,
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

#[tokio::test(flavor = "multi_thread")]
async fn default_start_resumes_an_interrupted_teams_request() {
    let Some(mut house) = House::open().await else {
        return;
    };
    let version = house.call("system.version", json!({})).await;
    assert_eq!(version["product"], "TermLoop Teams");
    let web = house.directory.join("web");
    std::fs::create_dir_all(&web).unwrap();
    std::fs::write(web.join("index.html"), "the dashboard").unwrap();
    let web_root = json!({ "webRoot": web.canonicalize().unwrap() });
    house.call("access.browserSet", web_root).await;
    let port = free_port();
    house.call("access.enable", json!({ "port": port })).await;
    assert!(front_page(port).contains("the dashboard"));
    let first_run = house.directory.join("runs/0/args");
    house.someone_asks();
    house.state_is("working").await;
    for _ in 0..600 {
        if first_run.exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(first_run.exists());
    house.kill();
    house.product = None;
    house.start().await;
    house.connected().await;
    assert!(front_page(port).contains("the dashboard"));
    house.agent_asks_back(1).await;
    house.state_is("waitingForPerson").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn refuses_other_products_before_opening_state_and_defaults_to_teams() {
    let Some(mut house) = House::empty().await else {
        return;
    };
    for wrong in ["desktop", "team"] {
        house.product = Some(wrong);
        let said = house.start_is_refused();
        assert!(
            said.contains(&format!("TERMLOOP_PRODUCT must be teams, not '{wrong}'")),
            "{said}"
        );
        assert!(!house.directory.join("state").exists());
    }
    house.product = None;
    house.start().await;
    let version = house.call("system.version", json!({})).await;
    assert_eq!(version["product"], "TermLoop Teams");
    let capabilities = house.call("system.capabilities", json!({})).await;
    assert_eq!(capabilities["methods"], json!(METHODS));
    assert_eq!(house.slack_connections(), 0);
}
