//! S3-compatible remote backup transport with pure-Rust AWS Signature Version 4 (SigV4).
//!
//! Uses `sha2::Sha256` with an RFC 2104 HMAC-SHA256 helper and `ureq 3.5` (zero AWS SDK
//! or `hmac`/`chrono` bloat). Compatible with AWS S3, Cloudflare R2, MinIO, Aliyun OSS,
//! Tencent COS, and other S3-compatible object stores.

use std::fmt::Write as _;
use std::io::Read;
use std::time::Duration;

use sha2::{Digest, Sha256};
use url::Url;

use super::agent_for;
use super::archive::{MAX_BACKUP_BYTES, SYNC_ARCHIVE_FILENAME, format_amz_timestamps, now_millis};
use super::config::S3Config;
use super::security::unprotect_secret;
use crate::backend::CloudTestReport;

/// RFC 2104 HMAC-SHA256 implemented directly on `sha2::Sha256`.
fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut padded = [0u8; BLOCK];
    if key.len() > BLOCK {
        let digest = Sha256::digest(key);
        padded[..32].copy_from_slice(&digest);
    } else {
        padded[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; BLOCK];
    let mut opad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        ipad[i] ^= padded[i];
        opad[i] ^= padded[i];
    }

    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    to_hex(&digest)
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn aws_percent_encode(input: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let unreserved = matches!(
            *byte,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~'
        );
        if unreserved || (!encode_slash && *byte == b'/') {
            out.push(*byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

fn canonical_query_string(params: &[(&str, &str)]) -> String {
    let mut encoded: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| (aws_percent_encode(k, true), aws_percent_encode(v, true)))
        .collect();
    encoded.sort();
    encoded
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

pub struct S3UrlParts {
    pub url: String,
    pub host: String,
    pub canonical_uri: String,
    pub full_key: String,
}

pub fn resolve_s3_url(cfg: &S3Config, key: Option<&str>) -> Result<S3UrlParts, String> {
    let raw_endpoint = cfg.endpoint.trim().trim_end_matches('/');
    if raw_endpoint.is_empty() {
        return Err("请先填写 S3 Endpoint".into());
    }
    if !(raw_endpoint.starts_with("http://") || raw_endpoint.starts_with("https://")) {
        return Err("S3 Endpoint 必须以 http:// 或 https:// 开头".into());
    }
    let bucket = cfg.bucket.trim();
    if bucket.is_empty() {
        return Err("请先填写 S3 Bucket 名称".into());
    }

    let parsed = Url::parse(raw_endpoint).map_err(|e| format!("无效的 S3 Endpoint: {e}"))?;
    let scheme = parsed.scheme();
    let original_host = parsed
        .host_str()
        .ok_or_else(|| "S3 Endpoint 缺少主机名".to_owned())?;
    let port = parsed.port();
    let base_path = parsed.path().trim_end_matches('/');

    let full_key = match (cfg.prefix.trim().trim_matches('/'), key) {
        ("", Some(k)) => k.to_owned(),
        (p, Some(k)) => format!("{p}/{k}"),
        (p, None) => p.to_owned(),
    };

    let (host, raw_uri) = if cfg.path_style {
        let host = match port {
            Some(p) => format!("{original_host}:{p}"),
            None => original_host.to_owned(),
        };
        let uri = if full_key.is_empty() {
            format!("{base_path}/{bucket}")
        } else {
            format!("{base_path}/{bucket}/{full_key}")
        };
        (host, uri)
    } else {
        let host = match port {
            Some(p) => format!("{bucket}.{original_host}:{p}"),
            None => format!("{bucket}.{original_host}"),
        };
        let uri = if full_key.is_empty() {
            if base_path.is_empty() {
                "/".to_owned()
            } else {
                base_path.to_owned()
            }
        } else {
            format!("{base_path}/{full_key}")
        };
        (host, uri)
    };

    let with_leading = if raw_uri.starts_with('/') {
        raw_uri
    } else {
        format!("/{raw_uri}")
    };
    let canonical_uri = aws_percent_encode(&with_leading, false);
    let url = format!("{scheme}://{host}{canonical_uri}");
    Ok(S3UrlParts {
        url,
        host,
        canonical_uri,
        full_key,
    })
}

fn derive_signing_key(secret: &str, date_stamp: &str, region: &str, service: &str) -> [u8; 32] {
    let k_secret = format!("AWS4{secret}");
    let k_date = hmac_sha256(k_secret.as_bytes(), date_stamp.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    hmac_sha256(&k_service, b"aws4_request")
}

/// Computes `(Authorization, x-amz-date, x-amz-content-sha256)` headers for AWS SigV4.
pub fn sign_request(
    cfg: &S3Config,
    method: &str,
    canonical_uri: &str,
    query_string: &str,
    host: &str,
    payload: &[u8],
    epoch_ms: u64,
) -> Result<(String, String, String), String> {
    let access_key = cfg.access_key_id.trim();
    let secret = unprotect_secret(&cfg.secret_access_key);
    if access_key.is_empty() || secret.is_empty() {
        return Err("请先填写 S3 Access Key ID 与 Secret Access Key".into());
    }

    let (date_stamp, amz_date) = format_amz_timestamps(epoch_ms);
    let payload_hash = sha256_hex(payload);
    let region = if cfg.region.trim().is_empty() {
        "auto"
    } else {
        cfg.region.trim()
    };

    let canonical_headers =
        format!("host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n");
    let signed_headers = "host;x-amz-content-sha256;x-amz-date";
    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{query_string}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
    );
    let canonical_hash = sha256_hex(canonical_request.as_bytes());
    let scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{canonical_hash}");
    let signing_key = derive_signing_key(&secret, &date_stamp, region, "s3");
    let signature = to_hex(&hmac_sha256(&signing_key, string_to_sign.as_bytes()));
    let auth = format!(
        "AWS4-HMAC-SHA256 Credential={access_key}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
    );
    Ok((auth, amz_date, payload_hash))
}

fn send_signed(
    cfg: &S3Config,
    method: &str,
    parts: &S3UrlParts,
    query_params: &[(&str, &str)],
    content_type: Option<&str>,
    body: &[u8],
) -> Result<(u16, Vec<u8>), String> {
    let query = canonical_query_string(query_params);
    let (auth, amz_date, payload_hash) = sign_request(
        cfg,
        method,
        &parts.canonical_uri,
        &query,
        &parts.host,
        body,
        now_millis(),
    )?;
    let full_url = if query.is_empty() {
        parts.url.clone()
    } else {
        format!("{}?{query}", parts.url)
    };
    let mut builder = ureq::http::Request::builder()
        .method(method)
        .uri(&full_url)
        .header("Host", &parts.host)
        .header("Authorization", auth)
        .header("x-amz-date", amz_date)
        .header("x-amz-content-sha256", payload_hash)
        .header("User-Agent", "MioClip-S3/1.0");
    if let Some(ct) = content_type {
        builder = builder.header("Content-Type", ct);
    }

    let timeout = if matches!(method, "PUT" | "GET") {
        Duration::from_secs(120)
    } else {
        Duration::from_secs(30)
    };
    let agent = agent_for(&full_url);
    let resp = if body.is_empty() {
        let req = builder
            .body(())
            .map_err(|e| format!("构造 S3 请求失败: {e}"))?;
        let req = agent
            .configure_request(req)
            .timeout_global(Some(timeout))
            .build();
        agent
            .run(req)
            .map_err(|e| format!("S3 {method} 请求失败: {e}"))?
    } else {
        let req = builder
            .body(body)
            .map_err(|e| format!("构造 S3 请求失败: {e}"))?;
        let req = agent
            .configure_request(req)
            .timeout_global(Some(timeout))
            .build();
        agent
            .run(req)
            .map_err(|e| format!("S3 {method} 请求失败: {e}"))?
    };

    let status = resp.status().as_u16();
    let mut data = Vec::new();
    resp.into_body()
        .into_reader()
        .take(MAX_BACKUP_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("读取 S3 响应失败: {e}"))?;
    if data.len() as u64 > MAX_BACKUP_BYTES {
        return Err("S3 云端备份文件超过 64 MB 限制".into());
    }
    Ok((status, data))
}

fn xml_tag_value<'a>(block: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = block.find(&open)? + open.len();
    let end = block[start..].find(&close)?;
    Some(block[start..start + end].trim())
}

/// Extracts `(key, size)` tuples from an S3 `ListBucketResult` XML payload.
pub fn parse_list_objects(xml: &str) -> Vec<(String, Option<u64>)> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<Contents>") {
        let after = &rest[start + "<Contents>".len()..];
        let Some(end) = after.find("</Contents>") else {
            break;
        };
        let block = &after[..end];
        if let Some(key) = xml_tag_value(block, "Key") {
            let size = xml_tag_value(block, "Size").and_then(|s| s.parse::<u64>().ok());
            out.push((key.to_owned(), size));
        }
        rest = &after[end + "</Contents>".len()..];
    }
    out
}

fn map_s3_error(status: u16, action: &str) -> String {
    match status {
        401 | 403 => {
            format!("{action}失败 (HTTP {status})：请检查 Access Key / Secret Key / Region 与权限")
        }
        404 => format!("{action}失败 (HTTP 404)：Bucket 或对象不存在"),
        _ => format!("{action}失败：S3 返回 HTTP {status}"),
    }
}

pub fn test_connection(cfg: &S3Config) -> Result<CloudTestReport, String> {
    let list_parts = resolve_s3_url(
        &S3Config {
            prefix: String::new(),
            ..cfg.clone()
        },
        None,
    )?;
    let target_parts = resolve_s3_url(cfg, Some(SYNC_ARCHIVE_FILENAME))?;
    let (status, body) = send_signed(
        cfg,
        "GET",
        &list_parts,
        &[
            ("list-type", "2"),
            ("max-keys", "10"),
            ("prefix", &target_parts.full_key),
        ],
        None,
        b"",
    )?;
    if !(200..300).contains(&status) {
        return Err(map_s3_error(status, "连接 S3"));
    }

    let objects = parse_list_objects(&String::from_utf8_lossy(&body));
    let found = objects
        .into_iter()
        .find(|(k, _)| k == &target_parts.full_key);
    let (remote_exists, remote_bytes) = match found {
        Some((_, size)) => (true, size),
        None => (false, None),
    };

    Ok(CloudTestReport {
        ok: true,
        provider: "s3".into(),
        remote_exists,
        remote_bytes,
        target_url: target_parts.url,
        message: if remote_exists {
            "连接成功，已检测到云端备份".into()
        } else {
            "连接成功，云端尚无备份文件".into()
        },
    })
}

pub fn upload(cfg: &S3Config, zip_bytes: &[u8]) -> Result<String, String> {
    let parts = resolve_s3_url(cfg, Some(SYNC_ARCHIVE_FILENAME))?;
    let (status, _) = send_signed(cfg, "PUT", &parts, &[], Some("application/zip"), zip_bytes)?;
    if (200..300).contains(&status) {
        Ok(parts.url)
    } else {
        Err(map_s3_error(status, "上传 S3 备份"))
    }
}

pub fn download(cfg: &S3Config) -> Result<(Vec<u8>, String), String> {
    let parts = resolve_s3_url(cfg, Some(SYNC_ARCHIVE_FILENAME))?;
    let (status, data) = send_signed(cfg, "GET", &parts, &[], None, b"")?;
    if (200..300).contains(&status) {
        Ok((data, parts.url))
    } else if status == 404 {
        Err("云端未找到备份文件 (mioclip-sync.zip)".into())
    } else {
        Err(map_s3_error(status, "下载 S3 备份"))
    }
}

pub fn delete_remote(cfg: &S3Config) -> Result<(), String> {
    let parts = resolve_s3_url(cfg, Some(SYNC_ARCHIVE_FILENAME))?;
    let (status, _) = send_signed(cfg, "DELETE", &parts, &[], None, b"")?;
    if (200..300).contains(&status) || matches!(status, 204 | 404) {
        Ok(())
    } else {
        Err(map_s3_error(status, "清空 S3 备份"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    #[test]
    fn hmac_sha256_matches_rfc4231_test_case_2() {
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            to_hex(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn resolves_path_style_and_virtual_host_urls() {
        let mut cfg = S3Config {
            endpoint: "https://s3.example.com:9000".into(),
            bucket: "my-bucket".into(),
            prefix: "/mioclip/".into(),
            path_style: true,
            ..Default::default()
        };
        let p = resolve_s3_url(&cfg, Some("mioclip-sync.zip")).unwrap();
        assert_eq!(p.host, "s3.example.com:9000");
        assert_eq!(
            p.url,
            "https://s3.example.com:9000/my-bucket/mioclip/mioclip-sync.zip"
        );

        cfg.path_style = false;
        let v = resolve_s3_url(&cfg, Some("mioclip-sync.zip")).unwrap();
        assert_eq!(v.host, "my-bucket.s3.example.com:9000");
        assert_eq!(
            v.url,
            "https://my-bucket.s3.example.com:9000/mioclip/mioclip-sync.zip"
        );
    }

    #[test]
    fn sigv4_signature_is_deterministic() {
        let cfg = S3Config {
            endpoint: "https://s3.amazonaws.com".into(),
            region: "us-east-1".into(),
            bucket: "demo".into(),
            access_key_id: "AKIAEXAMPLE".into(),
            secret_access_key: "SECRETEXAMPLE".into(),
            ..Default::default()
        };
        let (a1, d1, h1) = sign_request(
            &cfg,
            "GET",
            "/demo",
            "list-type=2",
            "s3.amazonaws.com",
            b"",
            1_700_000_000_000,
        )
        .unwrap();
        let (a2, d2, h2) = sign_request(
            &cfg,
            "GET",
            "/demo",
            "list-type=2",
            "s3.amazonaws.com",
            b"",
            1_700_000_000_000,
        )
        .unwrap();
        assert_eq!(a1, a2);
        assert_eq!(d1, d2);
        assert_eq!(h1, h2);
        assert!(a1.starts_with("AWS4-HMAC-SHA256 Credential=AKIAEXAMPLE/"));
    }

    #[test]
    fn s3_round_trip_against_mock_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let store: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
        let store_c = Arc::clone(&store);

        let handle = thread::spawn(move || {
            for _ in 0..5 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                    break;
                }
                let mut content_len = 0usize;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let t = line.trim();
                    if t.is_empty() {
                        break;
                    }
                    if let Some(v) = t.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0u8; content_len];
                if content_len > 0 {
                    let _ = reader.read_exact(&mut body);
                }
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let target = parts.next().unwrap_or("");

                match method {
                    "PUT" => {
                        *store_c.lock().unwrap() = Some(body);
                        let _ = stream.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                    "GET" if target.contains("list-type=2") => {
                        let maybe = store_c.lock().unwrap().clone();
                        let xml = if let Some(b) = maybe {
                            format!(
                                "<ListBucketResult><Contents><Key>mioclip/mioclip-sync.zip</Key><Size>{}</Size></Contents></ListBucketResult>",
                                b.len()
                            )
                        } else {
                            "<ListBucketResult></ListBucketResult>".into()
                        };
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{xml}",
                            xml.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                    }
                    "GET" => {
                        if let Some(b) = store_c.lock().unwrap().clone() {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                b.len()
                            );
                            let _ = stream.write_all(hdr.as_bytes());
                            let _ = stream.write_all(&b);
                        } else {
                            let _ = stream.write_all(
                                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            );
                        }
                    }
                    "DELETE" => {
                        *store_c.lock().unwrap() = None;
                        let _ = stream.write_all(
                            b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                    _ => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Write);
            }
        });

        let cfg = S3Config {
            endpoint: format!("http://{addr}"),
            region: "us-east-1".into(),
            bucket: "test-bucket".into(),
            prefix: "mioclip".into(),
            access_key_id: "ak".into(),
            secret_access_key: "sk".into(),
            path_style: true,
            ..Default::default()
        };
        upload(&cfg, b"s3-zip-data").unwrap();
        let report = test_connection(&cfg).unwrap();
        assert!(report.ok && report.remote_exists);
        assert_eq!(report.remote_bytes, Some(11));
        let (downloaded, _) = download(&cfg).unwrap();
        assert_eq!(downloaded, b"s3-zip-data");
        delete_remote(&cfg).unwrap();
        let report2 = test_connection(&cfg).unwrap();
        assert!(!report2.remote_exists);
        let _ = handle.join();
    }

    #[test]
    #[ignore = "requires running real S3 server via MIOCLIP_TEST_S3_ENDPOINT"]
    fn real_s3_server_round_trip() {
        let endpoint = std::env::var("MIOCLIP_TEST_S3_ENDPOINT").expect("MIOCLIP_TEST_S3_ENDPOINT");
        let bucket = std::env::var("MIOCLIP_TEST_S3_BUCKET").expect("MIOCLIP_TEST_S3_BUCKET");
        let region = std::env::var("MIOCLIP_TEST_S3_REGION").unwrap_or_else(|_| "us-east-1".into());
        let access_key_id = std::env::var("MIOCLIP_TEST_S3_AK").expect("MIOCLIP_TEST_S3_AK");
        let secret_access_key = std::env::var("MIOCLIP_TEST_S3_SK").expect("MIOCLIP_TEST_S3_SK");
        let cfg = S3Config {
            endpoint,
            region,
            bucket,
            prefix: "mioclip-test".into(),
            access_key_id,
            secret_access_key,
            path_style: true,
            ..Default::default()
        };

        let init = test_connection(&cfg).expect("initial S3 test_connection");
        assert!(init.ok);
        let payload = b"mioclip-real-s3-round-trip-payload";
        upload(&cfg, payload).expect("real S3 upload");
        let after_up = test_connection(&cfg).expect("post-upload S3 test_connection");
        assert!(after_up.remote_exists);
        assert_eq!(after_up.remote_bytes, Some(payload.len() as u64));
        let (got, _) = download(&cfg).expect("real S3 download");
        assert_eq!(got, payload);
        delete_remote(&cfg).expect("real S3 delete");
        let after_del = test_connection(&cfg).expect("post-delete S3 test_connection");
        assert!(!after_del.remote_exists);
    }
}
