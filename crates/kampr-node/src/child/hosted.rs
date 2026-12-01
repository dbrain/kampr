//! How a host meets `kampr hosted` on another machine: it waits for the line that says the command
//! is kampr, and only then hands the child's key down its stdin.

use super::PeerStdio;
use anyhow::{Context, Result, bail};
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const VERSION: u32 = 1;
/// Opens the line the far side explains itself with before it exits.
pub const REFUSED: &str = "kampr-refused: ";
const GREETING: &str = "kampr-hosted ";
/// A login shell's own output ahead of the greeting.
const NOISE: u64 = 64 * 1024;
const MEETING: Duration = Duration::from_secs(45);

/// On a line of its own, whatever the login shell printed without ending one.
pub fn greeting() -> String {
    format!("\n{GREETING}{VERSION}\n")
}

pub async fn meet<R, W>(reader: &mut R, writer: &mut W, spec: &PeerStdio) -> Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    tokio::time::timeout(MEETING, greeted(reader))
        .await
        .context("kampr there did not answer in time")??;
    writer
        .write_all(format!("{}\n", spec.encode()).as_bytes())
        .await?;
    writer.flush().await?;
    Ok(())
}

async fn greeted<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<()> {
    let mut reader = reader.take(NOISE);
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line).await? == 0 {
            bail!("the command ended before kampr answered");
        }
        let text = String::from_utf8_lossy(&line);
        let Some(version) = text.trim_end().strip_prefix(GREETING) else {
            continue;
        };
        if version != VERSION.to_string() {
            bail!("kampr there speaks hosted protocol {version}, and this one speaks {VERSION}");
        }
        return Ok(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> PeerStdio {
        PeerStdio {
            node_id: "01J-c-ssh-x".into(),
            node_name: "x".into(),
            key: "secret".into(),
            hub_key: "hub".into(),
        }
    }

    async fn met(said: &str) -> (Result<()>, String, String) {
        let mut reader = said.as_bytes();
        let mut wrote = Vec::new();
        let met = meet(&mut reader, &mut wrote, &spec()).await;
        let rest = String::from_utf8(reader.to_vec()).unwrap();
        (met, String::from_utf8(wrote).unwrap(), rest)
    }

    #[tokio::test]
    async fn the_key_goes_only_to_a_kampr_that_answered_and_shell_noise_is_skipped() {
        let (answer, wrote, rest) = met("welcome\n\nkampr-hosted 1\n{\"t\":\"mesh.hello\"}\n").await;
        assert!(answer.is_ok(), "{answer:?}");
        assert_eq!(wrote, format!("{}\n", spec().encode()));
        assert_eq!(
            rest, "{\"t\":\"mesh.hello\"}\n",
            "the link's own bytes are left for it"
        );

        for (said, why) in [
            ("welcome\n", "ended before kampr answered"),
            ("kampr-hosted 2\n", "hosted protocol 2"),
        ] {
            let (answer, wrote, _) = met(said).await;
            assert!(format!("{:#}", answer.unwrap_err()).contains(why));
            assert_eq!(wrote, "", "{said:?} was handed the key");
        }
    }
}
