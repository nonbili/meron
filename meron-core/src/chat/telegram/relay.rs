//! The way to the app's proxy. grammers only speaks SOCKS5, and looks up the
//! proxy's address with a resolver that Android has no settings for. So it is
//! given a SOCKS5 server on this device, which passes everything on through
//! [`crate::proxy`]. It has a password, as other apps can reach it too.

use crate::log::Level;
use crate::proxy::{self, ProxyConfig};
use anyhow::{Context, Result, bail, ensure};
use rand::Rng as _;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{AbortHandle, JoinSet};

/// How long a client may take to say where it wants to go.
const GREETING: Duration = Duration::from_secs(10);

/// Stops, with all that goes through it, when dropped.
pub struct Relay {
    pub url: String,
    task: AbortHandle,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Relay {
    pub fn start(proxy: ProxyConfig) -> Result<Self> {
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .context("open the way to the proxy")?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let password = format!("{:032x}", rand::thread_rng().r#gen::<u128>());
        let url = format!("socks5://meron:{password}@127.0.0.1:{port}");
        let listener = TcpListener::from_std(listener)?;
        let task = tokio::spawn(serve(listener, proxy, password)).abort_handle();
        Ok(Self { url, task })
    }
}

async fn serve(listener: TcpListener, proxy: ProxyConfig, password: String) {
    let mut open = JoinSet::new();
    loop {
        let client = tokio::select! {
            client = listener.accept() => client,
            Some(_) = open.join_next() => continue,
        };
        match client {
            Ok((client, _)) => {
                let (proxy, password) = (proxy.clone(), password.clone());
                open.spawn(async move {
                    if let Err(err) = pass_on(client, &proxy, &password).await {
                        crate::mlog!(Level::Warn, "chat", "telegram proxy: {err:#}");
                    }
                });
            }
            // Such as too many open files.
            Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
        }
    }
}

async fn pass_on(mut client: TcpStream, proxy: &ProxyConfig, password: &str) -> Result<()> {
    let (host, port) = tokio::time::timeout(GREETING, asked_for(&mut client, password))
        .await
        .context("no request came")??;
    let mut server = match proxy::connect_through(proxy, &host, port).await {
        Ok(server) => server,
        Err(err) => {
            let _ = client.write_all(&answer(5)).await;
            return Err(err);
        }
    };
    client.write_all(&answer(0)).await?;
    // How it ends is for the two ends to know.
    let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
    Ok(())
}

/// A reply (RFC 1928 §6) that names no address.
fn answer(code: u8) -> [u8; 10] {
    [5, code, 0, 1, 0, 0, 0, 0, 0, 0]
}

/// Where the client wants to go, once it has given the password.
async fn asked_for(client: &mut TcpStream, password: &str) -> Result<(String, u16)> {
    ensure!(client.read_u8().await? == 5, "not SOCKS5");
    let methods = short(client).await?;
    if !methods.contains(&2) {
        client.write_all(&[5, 0xff]).await?;
        bail!("no password was offered");
    }
    client.write_all(&[5, 2]).await?;
    ensure!(client.read_u8().await? == 1, "not a password");
    let _user = short(client).await?;
    let right = short(client).await? == password.as_bytes();
    client.write_all(&[1, u8::from(!right)]).await?;
    ensure!(right, "wrong password");

    let mut request = [0; 4];
    client.read_exact(&mut request).await?;
    ensure!(request[..2] == [5, 1], "not a request to connect");
    let host = match request[3] {
        1 => Ipv4Addr::from(client.read_u32().await?).to_string(),
        3 => String::from_utf8(short(client).await?)?,
        4 => Ipv6Addr::from(client.read_u128().await?).to_string(),
        _ => bail!("not an address"),
    };
    Ok((host, client.read_u16().await?))
}

/// Bytes that come after how many they are.
async fn short(client: &mut TcpStream) -> Result<Vec<u8>> {
    let mut bytes = vec![0; client.read_u8().await?.into()];
    client.read_exact(&mut bytes).await?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::ProxyKind;
    use grammers_mtsender::{ConnectionParams, NoRetries, SenderPool};
    use grammers_session::storages::MemorySession;
    use std::sync::Arc;
    use tokio::sync::mpsc;

    async fn http_proxy() -> ProxyConfig {
        watched_proxy().await.0
    }

    /// An HTTP proxy that answers every request itself, with what was asked.
    async fn watched_proxy() -> (ProxyConfig, mpsc::UnboundedReceiver<String>) {
        let (asked, requests) = mpsc::unbounded_channel();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut client, _) = listener.accept().await.unwrap();
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(client.read_u8().await.unwrap());
                }
                let line = String::from_utf8(head).unwrap();
                let line = line.lines().next().unwrap().to_string();
                client.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                client.write_all(line.as_bytes()).await.unwrap();
                let _ = asked.send(line);
            }
        });
        let proxy = ProxyConfig {
            kind: ProxyKind::Http,
            host: "127.0.0.1".into(),
            port,
            username: String::new(),
            password: String::new(),
        };
        (proxy, requests)
    }

    async fn ask(url: &str, password: Option<&str>) -> Result<String> {
        let url = url::Url::parse(url)?;
        let password = password.unwrap_or(url.password().unwrap());
        let mut relay = TcpStream::connect(("127.0.0.1", url.port().unwrap())).await?;
        relay.write_all(&[5, 2, 0, 2]).await?;
        let mut chosen = [0; 2];
        relay.read_exact(&mut chosen).await?;
        assert_eq!(chosen, [5, 2]);
        relay.write_all(&[1, 1, b'm', password.len() as u8]).await?;
        relay.write_all(password.as_bytes()).await?;
        let mut let_in = [0; 2];
        relay.read_exact(&mut let_in).await?;
        ensure!(let_in == [1, 0], "refused");
        relay.write_all(&[5, 1, 0, 1, 192, 0, 2, 7, 1, 187]).await?;
        let mut reply = [0; 10];
        relay.read_exact(&mut reply).await?;
        ensure!(reply[1] == 0, "unreachable");
        let mut said = String::new();
        relay.read_to_string(&mut said).await?;
        Ok(said)
    }

    #[tokio::test]
    async fn connections_go_through_the_proxy() {
        let relay = Relay::start(http_proxy().await).unwrap();
        let said = ask(&relay.url, None).await.unwrap();
        assert_eq!(said, "CONNECT 192.0.2.7:443 HTTP/1.1");
    }

    #[tokio::test]
    async fn only_who_has_the_password_gets_through() {
        let relay = Relay::start(http_proxy().await).unwrap();
        let err = ask(&relay.url, Some("guess")).await.unwrap_err();
        assert_eq!(err.to_string(), "refused");
    }

    #[tokio::test]
    async fn a_proxy_that_is_down_is_not_gone_around() {
        let mut proxy = http_proxy().await;
        // Bound, but nobody listens any more.
        let gone = TcpListener::bind("127.0.0.1:0").await.unwrap();
        proxy.port = gone.local_addr().unwrap().port();
        drop(gone);
        let relay = Relay::start(proxy).unwrap();
        let err = ask(&relay.url, None).await.unwrap_err();
        assert_eq!(err.to_string(), "unreachable");
    }

    #[tokio::test]
    async fn telegram_connects_through_it() {
        let (proxy, mut requests) = watched_proxy().await;
        let relay = Relay::start(proxy).unwrap();
        let params = ConnectionParams {
            proxy_url: Some(relay.url.clone()),
            retry_policy: Box::new(NoRetries),
            ..ConnectionParams::default()
        };
        let pool = SenderPool::with_configuration(Arc::new(MemorySession::default()), 1, params);
        let running = tokio::spawn(pool.runner.run());
        let ping = grammers_tl_types::functions::Ping { ping_id: 1 };
        let asking = pool.handle.thin.invoke_in_dc(2, &ping);
        let request = tokio::select! {
            request = requests.recv() => request.unwrap(),
            _ = async { let _ = asking.await; std::future::pending::<()>().await } => unreachable!(),
            _ = tokio::time::sleep(Duration::from_secs(10)) => panic!("it went another way"),
        };
        assert!(request.starts_with("CONNECT ") && request.ends_with(":443 HTTP/1.1"));
        running.abort();
    }
}
