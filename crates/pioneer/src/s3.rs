//! The one S3 call the menu makes: CreateBucket on the person's own SeaweedFS, signed with AWS Signature
//! Version 4 (SeaweedFS checks it against its identity file). Signed by hand with sha2, the crate the menu
//! already uses for checksums: no S3 library for one request.

use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The empty body's SHA-256, which every request here sends.
const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
/// SeaweedFS accepts any region; the store and its tools sign with this one.
const REGION: &str = "us-east-1";

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

/// HMAC-SHA256 (RFC 2104).
fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(data);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().to_vec()
}

/// The signing key for a day (`YYYYMMDD`), region and service.
fn signing_key(secret: &str, day: &str, region: &str, service: &str) -> Vec<u8> {
    let k = hmac(format!("AWS4{secret}").as_bytes(), day.as_bytes());
    let k = hmac(&k, region.as_bytes());
    let k = hmac(&k, service.as_bytes());
    hmac(&k, b"aws4_request")
}

/// The `Authorization` header for one request. `headers` are the signed ones, lower-case names, sorted by name;
/// `path` is already URI-encoded; `amz_date` is `YYYYMMDDTHHMMSSZ`.
#[allow(clippy::too_many_arguments)]
pub fn authorization(
    method: &str,
    path: &str,
    query: &str,
    headers: &[(&str, &str)],
    payload_sha256: &str,
    (access, secret): (&str, &str),
    region: &str,
    amz_date: &str,
) -> String {
    let canonical_headers: String = headers.iter().map(|(n, v)| format!("{n}:{}\n", v.trim())).collect();
    let signed: Vec<&str> = headers.iter().map(|(n, _)| *n).collect();
    let signed = signed.join(";");
    let request = format!("{method}\n{path}\n{query}\n{canonical_headers}\n{signed}\n{payload_sha256}");
    let day = &amz_date[..8];
    let scope = format!("{day}/{region}/s3/aws4_request");
    let to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}", sha256_hex(request.as_bytes()));
    let signature = hex::encode(hmac(&signing_key(secret, day, region, "s3"), to_sign.as_bytes()));
    format!("AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={signed}, Signature={signature}")
}

/// `YYYYMMDDTHHMMSSZ` for a moment (UTC), with no date library: days to a civil date (Howard Hinnant's method).
pub fn amz_date(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// What CreateBucket's answer means for us: made, or already ours (both done); anything else is the error.
pub fn created(status: u16, body: &str) -> bool {
    (200..300).contains(&status) || (status == 409 && body.contains("BucketAlreadyOwnedByYou"))
}

/// One signed request with an empty body to SeaweedFS's S3 port on this machine: its status and body.
fn send(agent: &ureq::Agent, method: &str, port: u16, path: &str, key: (&str, &str)) -> (u16, String) {
    let host = format!("127.0.0.1:{port}");
    let date = amz_date(SystemTime::now());
    let headers = [("host", host.as_str()), ("x-amz-content-sha256", EMPTY_SHA256), ("x-amz-date", date.as_str())];
    let auth = authorization(method, path, "", &headers, EMPTY_SHA256, key, REGION, &date);
    let url = format!("http://{host}{path}");
    let answer = if method == "HEAD" {
        agent.head(&url).header("x-amz-content-sha256", EMPTY_SHA256).header("x-amz-date", &date).header("Authorization", &auth).call()
    } else {
        agent.put(&url).header("x-amz-content-sha256", EMPTY_SHA256).header("x-amz-date", &date).header("Authorization", &auth).send_empty()
    };
    match answer {
        Ok(mut r) => (r.status().as_u16(), r.body_mut().read_to_string().unwrap_or_default()),
        Err(e) => (0, e.to_string()),
    }
}

/// Waits until SeaweedFS's S3 port on this machine answers HTTP at all (any status: it is up and serving), for
/// up to `wait`. The Datalake Service's start runs this first, so after a reboot it never starts before its
/// storage and runs on without it.
pub fn wait_until_answers(port: u16, wait: Duration) -> anyhow::Result<()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(3)))
        .http_status_as_error(false)
        .build()
        .into();
    let until = std::time::Instant::now() + wait;
    loop {
        if agent.get(&format!("http://127.0.0.1:{port}/")).call().is_ok() {
            return Ok(());
        }
        if std::time::Instant::now() > until {
            anyhow::bail!("SeaweedFS does not answer on 127.0.0.1:{port} after {} s", wait.as_secs());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Makes `bucket` on SeaweedFS's S3 port on this machine, as the identity with `key`; "already yours" is done.
/// A bucket of that name already made by another of the person's own identities (the Datalake Service makes its
/// files' bucket itself when it finds none) is done too, when `user` (that identity's key) reaches it.
/// SeaweedFS answers once it is up, so it asks for up to a minute.
pub fn create_bucket(port: u16, bucket: &str, key: (&str, &str), user: Option<(&str, &str)>) -> anyhow::Result<()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .build()
        .into();
    let path = format!("/{bucket}");
    let until = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let (status, body) = send(&agent, "PUT", port, &path, key);
        if created(status, &body) {
            return Ok(());
        }
        if status == 409 && body.contains("BucketAlreadyExists") {
            if let Some(user) = user {
                let (reach, _) = send(&agent, "HEAD", port, &path, user);
                if reach == 200 {
                    return Ok(());
                }
            }
            anyhow::bail!("SeaweedFS has a bucket {bucket} that is not yours: {}", body.trim());
        }
        // A refusal that will not change by asking again (a bad name, a key it does not know) stops at once.
        if (400..500).contains(&status) && status != 404 && status != 409 {
            anyhow::bail!("SeaweedFS did not make {bucket}: {status} {}", body.trim());
        }
        if std::time::Instant::now() > until {
            anyhow::bail!("SeaweedFS did not make {bucket}: {status} {}", body.trim());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn waiting_for_storage_ends_when_the_port_answers_and_fails_when_it_never_does() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut c, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = c.read(&mut buf);
            let _ = c.write_all(b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n");
        });
        assert!(wait_until_answers(port, Duration::from_secs(5)).is_ok());
        server.join().unwrap();
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let err = wait_until_answers(free, Duration::from_secs(1)).unwrap_err().to_string();
        assert!(err.contains("does not answer"), "{err}");
    }
    use super::*;

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 2.
        assert_eq!(
            hex::encode(hmac(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // Test case 6: a key longer than the block.
        assert_eq!(
            hex::encode(hmac(&[0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First")),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn signing_key_matches_aws_example() {
        // AWS's documented example of deriving a signing key.
        let k = signing_key("wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY", "20120215", "us-east-1", "iam");
        assert_eq!(hex::encode(k), "f4780e2d9f65fa895f9c67b32ce1baf0b0d8a43505a000a1a9e090d414db404d");
    }

    /// AWS's published example access key id, from its Signature Version 4 guide: not a credential.
    const EXAMPLE_ACCESS: &str = "AKIAIOSFODNN7EXAMPLE"; // gitleaks:allow

    #[test]
    fn signature_matches_aws_s3_get_object_example() {
        // AWS's S3 Signature Version 4 example: GET /test.txt with a Range header.
        let headers = [
            ("host", "examplebucket.s3.amazonaws.com"),
            ("range", "bytes=0-9"),
            ("x-amz-content-sha256", EMPTY_SHA256),
            ("x-amz-date", "20130524T000000Z"),
        ];
        let a = authorization(
            "GET",
            "/test.txt",
            "",
            &headers,
            EMPTY_SHA256,
            (EXAMPLE_ACCESS, "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
            "us-east-1",
            "20130524T000000Z",
        );
        assert_eq!(
            a,
            format!(
                "AWS4-HMAC-SHA256 Credential={EXAMPLE_ACCESS}/20130524/us-east-1/s3/aws4_request, \
                 SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, \
                 Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
            )
        );
    }

    #[test]
    fn dates_in_amz_form() {
        let at = |s: u64| amz_date(UNIX_EPOCH + Duration::from_secs(s));
        assert_eq!(at(0), "19700101T000000Z");
        assert_eq!(at(1_369_353_600), "20130524T000000Z");
        assert_eq!(at(951_782_400), "20000229T000000Z"); // a leap day
        assert_eq!(at(1_797_551_999), "20261217T235959Z");
    }

    #[test]
    fn already_ours_is_done_and_someone_elses_is_not() {
        assert!(created(200, ""));
        assert!(created(409, "<Code>BucketAlreadyOwnedByYou</Code>"));
        assert!(!created(409, "<Code>BucketAlreadyExists</Code>"));
        assert!(!created(403, "<Code>AccessDenied</Code>"));
    }
}
