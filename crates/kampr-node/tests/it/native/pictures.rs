//! docs/32: a picture a program draws in a Kampr session is served to whoever can see the pane.

use super::*;
use base64::Engine;
use kampr_journal::Source;

const IMAGE: u32 = 4242;

fn png() -> Vec<u8> {
    let mut out = Vec::new();
    image::RgbImage::new(10, 4)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

/// A program that draws as Claude Code does: a virtual placement, then its cells.
fn drawing(png: &[u8]) -> Vec<u8> {
    let b64 = base64::engine::general_purpose::STANDARD.encode(png);
    let mut out = format!("\x1b_Ga=T,U=1,q=2,f=100,i={IMAGE},c=5,r=2;{b64}\x1b\\");
    let ((r, g, b), _) = kampr_core::placeholder::ink(IMAGE);
    out.push_str(&format!("\x1b[38;2;{r};{g};{b}m"));
    for row in 0..2 {
        for col in 0..5 {
            out.push(kampr_core::placeholder::BASE);
            out.push_str(&kampr_core::placeholder::marks(IMAGE, row, col).unwrap());
        }
        out.push_str("\r\n");
    }
    out.push_str("\x1b[0mdrawn\r\n");
    out.into_bytes()
}

struct Fetched {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

async fn fetch(origin: &str, path: &str, token: &str) -> Fetched {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rest = origin.trim_start_matches("http://");
    let (host, port) = rest.split_once(':').unwrap();
    let mut stream = TcpStream::connect((host, port.parse::<u16>().unwrap()))
        .await
        .unwrap();
    let request = format!(
        "GET {path} HTTP/1.1\r\nAuthorization: Bearer {token}\r\nHost: {rest}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).await.unwrap();
    let split = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("a head");
    let head = String::from_utf8_lossy(&response[..split]).to_string();
    let mut lines = head.lines();
    let status = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
    let headers = lines
        .filter_map(|l| l.split_once(": "))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.to_string()))
        .collect();
    Fetched {
        status,
        headers,
        body: response[split + 4..].to_vec(),
    }
}

async fn drawn_session(h: &Harness, client: &mut Client) -> String {
    let work = h.work();
    std::fs::write(work.join("pic.bin"), drawing(&png())).unwrap();
    let id = client
        .create(&["sh", "-c", "cat pic.bin; exec cat"], json!({ "cwd": work }))
        .await;
    client.watch(&id, false).await;
    client.shows(&id, "drawn").await;
    id
}

#[tokio::test]
async fn a_picture_drawn_in_a_session_is_served_with_its_box_to_any_device_that_sees_it() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let id = drawn_session(&h, &mut client).await;
    let path = format!("/api/attachment/{id}/{}", Source::Graphic(IMAGE).encode());
    let looker = h.client_as(Role::Readonly).await;
    for token in [&client.token, &looker.token] {
        let got = fetch(&h.origin, &path, token).await;
        assert_eq!(got.status, 200, "{:?}", String::from_utf8_lossy(&got.body));
        assert_eq!(got.headers["content-type"], "image/png");
        assert_eq!(got.headers["x-kampr-cells"], "5x2");
        assert_eq!(got.body, png());
    }
    let missing = format!("/api/attachment/{id}/{}", Source::Graphic(IMAGE + 1).encode());
    assert_eq!(fetch(&h.origin, &missing, &client.token).await.status, 404);

    // On disk beside the node's state, not in the RAM the session's own directory is.
    let local = id.rsplit_once("/n:").expect("a native id").1;
    let kept = h.home.as_ref().unwrap().path().join("state/graphics").join(local);
    assert!(kept.join(format!("{IMAGE}.png")).is_file(), "{}", kept.display());
    assert!(!session_of(&h.root(), &id).path().join("graphics").exists());
    client.type_text(&id, "\x04").await;
    client.gone(&id).await;
    let deadline = std::time::Instant::now() + SOON;
    while kept.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "a forgotten session's pictures stayed"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn a_hub_fetching_a_picture_over_the_link_is_told_its_box() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let id = drawn_session(&h, &mut client).await;
    let device = h
        .node
        .auth
        .store()
        .create_device("hub", Role::Readonly, kampr_auth::now(), None, None, None)
        .await
        .expect("a device");
    let (hub_side, peer_side) = kampr_mesh::transport::pair();
    let (out, incoming) = peer_side.split();
    let session = tokio::spawn(kampr_node::session::run_on(
        out,
        incoming,
        h.node.clone(),
        device,
        "mesh:test".into(),
        kampr_node::session::Caller::Hub,
    ));
    use kampr_mesh::Outgoing;
    let (mut hub, mut heard) = hub_side.split();
    let mut seen = Vec::new();
    let ask =
        json!({ "t": "att.fetch", "rid": 7, "pane": id, "id": Source::Graphic(IMAGE).encode(), "window": 8 });
    assert!(hub.send(ask.to_string()).await);
    let open = from_the_peer(&mut heard, &mut seen, |v| {
        v["t"] == "att.open" || v["t"] == "att.error"
    })
    .await;
    assert_eq!(
        (&open["t"], &open["mime"], &open["cells"]),
        (&json!("att.open"), &json!("image/png"), &json!([5, 2])),
        "{open}"
    );
    session.abort();
}

/// kitty hands a terminal the shared memory or temporary file it reads, to delete. A session
/// `kampr attach` hosts has that terminal reading the same bytes, and it deletes it, so the node
/// must leave it be or the terminal finds nothing.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn shared_memory_a_program_sends_is_deleted_by_the_node_unless_a_host_terminal_reads_it() {
    let h = Harness::start().await;
    for hosted in [false, true] {
        let mut client = h.client().await;
        let work = h.work().join(if hosted { "hosted" } else { "bare" });
        std::fs::create_dir_all(&work).unwrap();
        let shm = format!("kampr-it-{}-{hosted}", std::process::id());
        let shared = std::path::Path::new("/dev/shm").join(&shm);
        std::fs::write(&shared, png()).unwrap();
        let name = base64::engine::general_purpose::STANDARD.encode(&shm);
        std::fs::write(
            work.join("pic.bin"),
            format!("\x1b_Ga=T,U=1,q=2,f=100,t=s,i={IMAGE},c=5,r=2;{name}\x1b\\drawn\r\n"),
        )
        .unwrap();
        let id = client
            .create(
                &[
                    "sh",
                    "-c",
                    "while [ ! -e go ]; do sleep 0.05; done; cat pic.bin; exec cat",
                ],
                json!({ "cwd": work }),
            )
            .await;
        let _host = hosted.then(|| {
            kampr_keep::register_host(
                &session_of(&h.root(), &id),
                kampr_keep::Host {
                    pid: std::process::id(),
                    herdr_pane: Some("w1:p3".into()),
                    herdr_socket: None,
                    cols: 80,
                    rows: 24,
                    answers_from: None,
                },
            )
            .expect("a host")
        });
        if hosted {
            client.pane(&id, |p| p["detached"] == json!(false)).await;
        }
        client.watch(&id, false).await;
        std::fs::write(work.join("go"), b"").unwrap();
        client.shows(&id, "drawn").await;
        let path = format!("/api/attachment/{id}/{}", Source::Graphic(IMAGE).encode());
        let got = fetch(&h.origin, &path, &client.token).await;
        assert_eq!((got.status, got.body == png()), (200, true), "hosted {hosted}");
        match hosted {
            true => assert!(shared.exists(), "deleted under the terminal that reads it"),
            false => {
                let gone = async {
                    while shared.exists() {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                };
                tokio::time::timeout(SOON, gone).await.expect("deleted once read");
            }
        }
        let _ = std::fs::remove_file(&shared);
    }
}

fn gradient(width: u32, height: u32, flip: bool) -> image::RgbImage {
    image::RgbImage::from_fn(width, height, |x, y| {
        let (a, b) = ((x * 255 / width) as u8, (y * 255 / height) as u8);
        if flip {
            image::Rgb([255 - a, b, a])
        } else {
            image::Rgb([a, b, 255 - a])
        }
    })
}

fn encoded(picture: &image::RgbImage) -> Vec<u8> {
    let mut out = Vec::new();
    picture
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

/// Claude Code draws a picture it was given as a thumbnail sized to its box, never the picture.
/// One that came in through Kampr's own paste is still on this node, so asking for the original
/// is answered with it; one that is gone, or never came that way, with the thumbnail.
#[tokio::test]
async fn the_original_of_a_pasted_picture_is_served_in_place_of_its_thumbnail_while_it_is_kept() {
    let h = Harness::start().await;
    let mut client = h.client().await;
    let original = gradient(800, 320, false);
    let thumbnail = image::imageops::resize(&original, 50, 20, image::imageops::FilterType::Triangle);
    let pastes = h.node.state_dir.join("pastes");
    std::fs::create_dir_all(&pastes).unwrap();
    // Pasted after it, so newer: only what each holds tells them apart.
    let kept = pastes.join("shot-1.png");
    std::fs::write(&kept, encoded(&original)).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(pastes.join("decoy-2.png"), encoded(&gradient(800, 320, true))).unwrap();
    std::fs::write(
        pastes.join("other-shape-3.png"),
        encoded(&gradient(800, 800, false)),
    )
    .unwrap();

    let work = h.work();
    std::fs::write(work.join("pic.bin"), drawing(&encoded(&thumbnail))).unwrap();
    let id = client
        .create(&["sh", "-c", "cat pic.bin; exec cat"], json!({ "cwd": work }))
        .await;
    client.watch(&id, false).await;
    client.shows(&id, "drawn").await;

    let asked = format!("/api/attachment/{id}/{}", Source::Original(IMAGE).encode());
    let looker = h.client_as(Role::Readonly).await;
    let got = fetch(&h.origin, &asked, &looker.token).await;
    assert_eq!(got.status, 200, "{:?}", String::from_utf8_lossy(&got.body));
    assert_eq!(
        got.body,
        encoded(&original),
        "the thumbnail was served while its original was kept"
    );

    std::fs::remove_file(&kept).unwrap();
    let got = fetch(&h.origin, &asked, &client.token).await;
    assert_eq!(got.status, 200);
    assert_eq!(
        got.body,
        encoded(&thumbnail),
        "with its original gone, the thumbnail is what there is"
    );

    let unknown = format!("/api/attachment/{id}/{}", Source::Original(IMAGE + 1).encode());
    assert_eq!(fetch(&h.origin, &unknown, &client.token).await.status, 404);
}
