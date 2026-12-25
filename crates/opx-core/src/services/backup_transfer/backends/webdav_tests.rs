//! 只接受整文件 PUT 的本地 WebDAV 测试端；不依赖网络服务或真实凭据。
use super::*;
use crate::services::backup_transfer::integrity::sha256_file;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::net::TcpListener;

async fn round_trip(truncate: bool) {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/dav", server.local_addr().unwrap());
    let dest: Destination = serde_json::from_value(serde_json::json!({
        "id":"test", "name":"dav", "kind":"webdav", "enabled":true, "auto_upload":false,
        "remote_base":base, "installed_ids":[], "accept_invalid_certs":true,
        "created_at":"now", "updated_at":"now"
    })).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let src = temp.path().join("source.zip");
    // 大于默认 8 MiB 分片，尾片单独留下时校验必须失败。
    let bytes = vec![0x37; 9 * 1024 * 1024];
    std::fs::write(&src, &bytes).unwrap();
    let (hash, total) = sha256_file(&src).unwrap();
    let job: TransferJob = serde_json::from_value(serde_json::json!({
        "id":"j", "snapshot_id":"20261222_120000", "installed_id":"i", "destination_id":"test",
        "source_key":"nginx", "software_name":"nginx", "software_version":"1.0", "snapshot_created_at":"t",
        "remote_path":{"template":"x", "dir":"folder/", "filename":"20261222_120000.zip"},
        "status":"Queued", "bytes_total":total, "bytes_sent":0, "created_at":"t"
    })).unwrap();
    let manifest: RemoteManifestSidecar = serde_json::from_value(serde_json::json!({
        "schema_version":1, "installed_id":"i", "snapshot":{
            "id":"20261222_120000", "source_key":"nginx", "source_version":"1.0",
            "created_at":"t", "major_version":1, "size_bytes":total, "format":"zip"
        }
    })).unwrap();
    let auth = Secret::new("local-test:example-only");
    let expected = format!("authorization: basic {}", base64_encode(auth.as_str())).to_lowercase();
    let serve = tokio::spawn(async move {
        let mut part = Vec::new();
        let mut requests = Vec::new();
        for _ in 0..if truncate { 4 } else { 7 } {
            let (socket, _) = server.accept().await.unwrap();
            let mut input = BufReader::new(socket);
            let mut line = String::new();
            input.read_line(&mut line).await.unwrap();
            let method = line.split_whitespace().next().unwrap().to_owned();
            let mut len = 0;
            let mut authenticated = false;
            loop {
                line.clear();
                assert_ne!(input.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" { break; }
                let header = line.trim().to_lowercase();
                if header == expected { authenticated = true; }
                assert!(!header.starts_with("content-range:"));
                if let Some(n) = header.strip_prefix("content-length:") { len = n.trim().parse().unwrap(); }
            }
            assert!(authenticated, "missing authentication on {method}");
            let mut body = vec![0; len];
            input.read_exact(&mut body).await.unwrap();
            let status = match method.as_str() {
                "PROPFIND" => "207 Multi-Status",
                "MKCOL" => "405 Method Not Allowed",
                "PUT" if part.is_empty() => {
                    assert_eq!(body, bytes);
                    part = body;
                    if truncate { part.truncate(1024 * 1024); }
                    "201 Created"
                }
                _ => "200 OK",
            };
            let response = if method == "GET" { &part[..] } else { &[] };
            let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", response.len());
            input.get_mut().write_all(head.as_bytes()).await.unwrap();
            input.get_mut().write_all(response).await.unwrap();
            requests.push(method);
        }
        requests
    });
    let backend = WebdavBackend::default();
    assert!(backend.test(&dest, Some(&auth)).await.unwrap().ok);
    let cancel = CancellationToken::new();
    assert_eq!(backend.put_file(&dest, Some(&auth), &job, &src, &cancel).await.unwrap(), total);
    let res = backend.finalize(&dest, Some(&auth), &job, &hash, &manifest).await;
    if truncate {
        assert!(matches!(res, Err(TransferError::IntegrityMismatch { .. })));
        assert_eq!(serve.await.unwrap(), ["PROPFIND", "MKCOL", "PUT", "GET"]);
    } else {
        res.unwrap();
        assert_eq!(serve.await.unwrap(), ["PROPFIND", "MKCOL", "PUT", "GET", "MOVE", "PUT", "PUT"]);
    }
}

#[tokio::test]
async fn authenticated_put_verify_move_and_sidecars() {
    tokio::time::timeout(Duration::from_secs(25), round_trip(false)).await.unwrap();
}

#[tokio::test]
async fn truncated_object_is_never_published() {
    tokio::time::timeout(Duration::from_secs(25), round_trip(true)).await.unwrap();
}
