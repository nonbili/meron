use super::*;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

/// A server that answers LIST with `list_reply` (its untagged lines, then the
/// tagged completion, `{tag}` standing for the command's tag).
async fn server(list_reply: &'static str) -> Session {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        let (reader, mut writer) = socket.into_split();
        writer.write_all(b"* OK IMAP4rev1 ready\r\n").await.unwrap();
        let mut lines = tokio::io::BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let (tag, command) = line.split_once(' ').unwrap();
            let reply = if command.starts_with("LIST") {
                list_reply.replace("{tag}", tag)
            } else {
                format!("{tag} OK done\r\n")
            };
            if writer.write_all(reply.as_bytes()).await.is_err() {
                break;
            }
        }
    });
    let tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut client = async_imap::Client::new(Stream::plain(tcp));
    client.read_response().await.unwrap().unwrap();
    client
        .login("test", "test")
        .await
        .map_err(|(err, _)| err)
        .unwrap()
}

#[tokio::test]
async fn a_completed_list_returns_every_folder_with_its_role() {
    let mut session = server(
        "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n\
         * LIST (\\HasNoChildren \\Trash) \"/\" \"Trash\"\r\n\
         * LIST (\\Noselect) \"/\" \"Work\"\r\n\
         {tag} OK LIST completed\r\n",
    )
    .await;
    let folders = list_folders(&mut session).await.unwrap();
    let listed: Vec<_> = folders
        .iter()
        .map(|folder| (folder.name.as_str(), folder.special_use.as_deref()))
        .collect();
    assert_eq!(
        listed,
        vec![
            ("INBOX", None),
            ("Trash", Some("trash")),
            ("Work", Some("noselect"))
        ]
    );
    assert_eq!(folders[0].delimiter.as_deref(), Some("/"));
}

// Folder sync forgets every folder missing from the list, so a LIST cut short
// by a failure must not pass for the whole list.
#[tokio::test]
async fn a_list_that_fails_after_some_names_is_an_error() {
    let mut session = server(
        "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n\
         {tag} NO LIST interrupted\r\n",
    )
    .await;
    let err = match list_folders(&mut session).await {
        Ok(folders) => panic!("listed {} folders", folders.len()),
        Err(err) => err,
    };
    assert!(format!("{err:#}").contains("LIST failed"), "{err:#}");
}
