use super::send_encrypted;
use crate::openpgp::keys;
use crate::openpgp::outgoing::SendKeys;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

/// What the fake submission server saw: connections opened and, per
/// accepted message, the RCPT TO addresses it went to.
#[derive(Default)]
pub(crate) struct Seen {
    connections: usize,
    pub(crate) delivered: Vec<Vec<String>>,
}

/// A plaintext SMTP server without AUTH that refuses RCPT for `refuse`.
pub(crate) async fn fake_smtp(refuse: &'static str) -> (u16, Arc<Mutex<Seen>>) {
    fake_smtp_with_data_reply(refuse, Some(b"250 queued\r\n")).await
}

async fn fake_smtp_with_data_reply(
    refuse: &'static str,
    data_reply: Option<&'static [u8]>,
) -> (u16, Arc<Mutex<Seen>>) {
    fake_smtp_dropping(refuse, data_reply, "").await
}

/// Like `fake_smtp_with_data_reply`, but takes a message for `drop_for`
/// and then hangs up without confirming it.
async fn fake_smtp_dropping(
    refuse: &'static str,
    data_reply: Option<&'static [u8]>,
    drop_for: &'static str,
) -> (u16, Arc<Mutex<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Seen::default()));
    let log = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                return;
            };
            log.lock().unwrap().connections += 1;
            let log = log.clone();
            tokio::spawn(async move {
                let (read, mut write) = socket.into_split();
                let mut lines = BufReader::new(read).lines();
                write.write_all(b"220 fake\r\n").await.unwrap();
                let mut rcpts = Vec::new();
                // MAIL inside an open transaction is refused (RFC 5321 4.1.4).
                let mut in_mail = false;
                while let Ok(Some(line)) = lines.next_line().await {
                    let upper = line.to_ascii_uppercase();
                    let reply: &[u8] = if upper.starts_with("EHLO") {
                        b"250-fake\r\n250 8BITMIME\r\n"
                    } else if upper.starts_with("MAIL") && in_mail {
                        b"503 nested MAIL command\r\n"
                    } else if upper.starts_with("MAIL") {
                        in_mail = true;
                        rcpts.clear();
                        b"250 ok\r\n"
                    } else if upper.starts_with("RCPT") {
                        let addr = line
                            .split(['<', '>'])
                            .nth(1)
                            .unwrap_or_default()
                            .to_string();
                        if addr == refuse {
                            b"550 no such user\r\n"
                        } else {
                            rcpts.push(addr);
                            b"250 ok\r\n"
                        }
                    } else if upper == "DATA" {
                        write.write_all(b"354 go\r\n").await.unwrap();
                        while let Ok(Some(body)) = lines.next_line().await {
                            if body == "." {
                                break;
                            }
                        }
                        in_mail = false;
                        log.lock()
                            .unwrap()
                            .delivered
                            .push(std::mem::take(&mut rcpts));
                        let dropped = log
                            .lock()
                            .unwrap()
                            .delivered
                            .last()
                            .is_some_and(|rcpts| rcpts.iter().any(|addr| addr == drop_for));
                        if dropped {
                            return;
                        }
                        let Some(reply) = data_reply else { return };
                        reply
                    } else if upper == "RSET" {
                        in_mail = false;
                        b"250 ok\r\n"
                    } else if upper == "QUIT" {
                        let _ = write.write_all(b"221 bye\r\n").await;
                        return;
                    } else {
                        b"250 ok\r\n"
                    };
                    if write.write_all(reply).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (port, seen)
}

fn creds(port: u16) -> crate::imap::Creds {
    crate::imap::Creds {
        host: "127.0.0.1".to_string(),
        port: 993,
        user: "me@example.org".to_string(),
        password: String::new(),
        tls: false,
        starttls: false,
        smtp_host: "127.0.0.1".to_string(),
        smtp_port: port,
        smtp_tls: false,
        smtp_starttls: false,
        auth_type: "password".to_string(),
        access_token: None,
        refresh_token: None,
        token_expires_at: 0,
        oauth_client_id: String::new(),
        oauth_client_secret: String::new(),
        oauth_token_url: String::new(),
        oauth_scope: String::new(),
        proxy: crate::proxy::ProxyChoice::Direct,
        cert_pin: None,
        smtp_cert_pin: None,
        rejected_grant: None,
    }
}

fn send_keys(bcc: &[&str]) -> SendKeys {
    let me = keys::generate(&["me@example.org".into()]).unwrap();
    let peer = |addr: &str| keys::generate(&[addr.to_string()]).unwrap().to_public_key();
    SendKeys {
        own: me.to_public_key(),
        signer: me,
        to_cc: vec![peer("to@example.org")],
        bcc: bcc
            .iter()
            .map(|addr| (addr.to_string(), peer(addr)))
            .collect(),
        autocrypt: "addr=me@example.org; keydata=AA==".to_string(),
    }
}

async fn send(port: u16, to: &str, bcc: &[&str]) -> anyhow::Result<super::EncryptedSend> {
    send_encrypted(
        &creds(port),
        "me@example.org",
        "Me",
        to,
        "",
        &bcc.join(", "),
        "Hello",
        "body",
        "",
        &[],
        "",
        "",
        "",
        "",
        &send_keys(bcc),
    )
    .await
}

/// A server that refuses AUTH as a command is fine for a send (it may be
/// an open relay), but a login check against it proves nothing about the
/// password, so it fails.
#[tokio::test]
async fn checking_a_login_fails_where_the_server_does_no_auth() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let Ok((socket, _)) = listener.accept().await else {
            return;
        };
        let (read, mut write) = socket.into_split();
        let mut lines = BufReader::new(read).lines();
        write.write_all(b"220 fake\r\n").await.unwrap();
        while let Ok(Some(line)) = lines.next_line().await {
            let upper = line.to_ascii_uppercase();
            let reply: &[u8] = if upper.starts_with("EHLO") {
                b"250-fake\r\n250 AUTH PLAIN LOGIN\r\n"
            } else if upper.starts_with("AUTH") {
                b"502 not implemented\r\n"
            } else {
                b"221 bye\r\n"
            };
            if write.write_all(reply).await.is_err() {
                return;
            }
        }
    });
    let mut creds = creds(port);
    creds.password = "anything".into();
    let err = super::check_login(&creds).await.unwrap_err();
    assert!(format!("{err:#}").contains("smtp auth"), "{err:#}");
}

#[tokio::test]
async fn checking_a_login_sends_nothing() {
    let (port, seen) = fake_smtp_with_data_reply("", None).await;
    super::check_login(&creds(port)).await.unwrap();
    assert!(seen.lock().unwrap().delivered.is_empty());
}

#[tokio::test]
async fn lost_smtp_result_after_data_is_unconfirmed() {
    let (port, seen) = fake_smtp_with_data_reply("", None).await;
    let err = send(port, "to@example.org", &[]).await.err().unwrap();
    assert!(err.is::<super::UnconfirmedDelivery>(), "{err:#}");
    assert_eq!(seen.lock().unwrap().delivered.len(), 1);
}

#[tokio::test]
async fn temporary_smtp_rejection_after_data_is_retryable() {
    let (port, _) = fake_smtp_with_data_reply("", Some(b"451 temporary failure\r\n")).await;
    let err = send(port, "to@example.org", &[]).await.err().unwrap();
    assert!(err.is::<super::RetryableConnection>(), "{err:#}");
}

#[tokio::test]
async fn every_copy_goes_out_over_one_connection() {
    let (port, seen) = fake_smtp("nobody@example.org").await;
    let sent = send(port, "to@example.org", &["b@example.org", "c@example.org"])
        .await
        .unwrap();
    assert!(sent.undelivered.is_empty());
    let seen = seen.lock().unwrap();
    assert_eq!(seen.connections, 1);
    assert_eq!(
        seen.delivered,
        vec![
            vec!["to@example.org".to_string()],
            vec!["b@example.org".to_string()],
            vec!["c@example.org".to_string()],
        ]
    );
}

// A Bcc copy the server took without confirming may have arrived: it is
// reported apart from refused copies, so nobody resends it as undelivered.
#[tokio::test]
async fn a_bcc_lost_after_data_is_unconfirmed_not_undelivered() {
    let (port, seen) = fake_smtp_dropping("", Some(b"250 queued\r\n"), "b@example.org").await;
    let sent = send(port, "to@example.org", &["b@example.org", "c@example.org"])
        .await
        .unwrap();
    assert!(sent.undelivered.is_empty());
    assert_eq!(sent.unconfirmed, vec!["b@example.org".to_string()]);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.connections, 2);
    assert_eq!(
        seen.delivered.last().unwrap(),
        &vec!["c@example.org".to_string()]
    );
}

// To/Cc already have the mail: a refused Bcc must not fail the send (a
// retry would deliver it twice and skip the Sent copy), and later Bcc
// recipients still get theirs.
#[tokio::test]
async fn a_refused_bcc_is_reported_and_the_rest_still_go_out() {
    let (port, seen) = fake_smtp("b@example.org").await;
    let sent = send(port, "to@example.org", &["b@example.org", "c@example.org"])
        .await
        .unwrap();
    assert_eq!(sent.undelivered, vec!["b@example.org".to_string()]);
    assert!(!sent.raw.is_empty());
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen.delivered,
        vec![
            vec!["to@example.org".to_string()],
            vec!["c@example.org".to_string()],
        ]
    );
}

// The To/Cc copy goes first: when it is refused nothing has gone out, so
// the send fails (a retry is clean) instead of reaching only the Bcc.
#[tokio::test]
async fn a_refused_to_copy_fails_before_any_bcc_goes_out() {
    let (port, seen) = fake_smtp("to@example.org").await;
    assert!(
        send(port, "to@example.org", &["b@example.org"])
            .await
            .is_err()
    );
    assert!(seen.lock().unwrap().delivered.is_empty());
}

#[tokio::test]
async fn nothing_delivered_is_an_error() {
    let (port, _seen) = fake_smtp("to@example.org").await;
    assert!(send(port, "to@example.org", &[]).await.is_err());
}
