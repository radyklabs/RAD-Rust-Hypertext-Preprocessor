use crate::interpreter::Interpreter;
use crate::lexer::Lexer;
use crate::parser::Parser;
use crate::value::{ArrayKey, RadrArray, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};

pub fn start_server(host: &str, root_dir: &str, start_port: u16) -> Result<(), String> {
    let root_path = PathBuf::from(root_dir);
    if !root_path.exists() || !root_path.is_dir() {
        return Err(format!(
            "[Server Error] Direktori '{}' tidak ditemukan",
            root_dir
        ));
    }

    let (listener, active_port) = if start_port == 0 {
        let l = TcpListener::bind(format!("{}:0", host))
            .map_err(|e| format!("[Server Error] Gagal membuka port acak: {}", e))?;
        let p = l.local_addr().map_err(|e| e.to_string())?.port();
        (l, p)
    } else {
        let mut bound = None;
        for candidate in start_port..start_port.saturating_add(50) {
            if let Ok(l) = TcpListener::bind(format!("{}:{}", host, candidate)) {
                bound = Some((l, candidate));
                break;
            }
        }
        bound.ok_or_else(|| {
            format!(
                "[Server Error] Tidak ditemukan port kosong di {}:{}",
                host, start_port
            )
        })?
    };

    if start_port != 0 && active_port != start_port {
        println!(
            "Info: Port {} sedang digunakan, beralih otomatis ke port {}.",
            start_port, active_port
        );
    }

    let display_host = if host == "0.0.0.0" { "localhost" } else { host };
    println!("RSHP Server berjalan di http://{}:{} (bind: {})", display_host, active_port, host);
    println!("Document root: {}", root_path.display());
    println!("Tekan Ctrl+C untuk berhenti.\n");

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                if let Err(e) = handle_connection(stream, &root_path) {
                    eprintln!("[HTTP Error] {}", e);
                }
            }
            Err(e) => eprintln!("[Connection Error] {}", e),
        }
    }

    Ok(())
}

pub fn start_background_server(host: &str, port: u16, root_dir: &Path) -> Result<u16, String> {
    if !root_dir.exists() || !root_dir.is_dir() {
        return Err(format!(
            "[Server Error] Direktori '{}' tidak ditemukan",
            root_dir.display()
        ));
    }

    let listener = TcpListener::bind(format!("{}:{}", host, port))
        .map_err(|e| format!("[Server Error] Gagal mengikat {}:{}: {}", host, port, e))?;

    let assigned_port = listener
        .local_addr()
        .map_err(|e| format!("[Server Error] Gagal membaca alamat lokal: {}", e))?
        .port();

    let root_clone = root_dir.to_path_buf();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = handle_connection(stream, &root_clone);
        }
    });

    Ok(assigned_port)
}

fn read_line_limited<R: BufRead>(reader: &mut R, max: usize) -> Result<String, String> {
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let available = reader.fill_buf().map_err(|e| format!("Gagal membaca request: {}", e))?;
        if available.is_empty() { break; }
        if let Some(pos) = available.iter().position(|b| *b == b'\n') {
            let take = pos + 1;
            if buf.len() + take > max { return Err("__LINE_TOO_LONG__".to_string()); }
            buf.extend_from_slice(&available[..take]);
            reader.consume(take);
            break;
        } else {
            let take = available.len();
            if buf.len() + take > max { return Err("__LINE_TOO_LONG__".to_string()); }
            buf.extend_from_slice(available);
            reader.consume(take);
        }
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn handle_connection(mut stream: TcpStream, root_dir: &Path) -> Result<(), String> {
    let started = std::time::Instant::now();
    let remote_addr = stream.peer_addr().map(|a| a.ip().to_string()).unwrap_or_default();
    let server_port = stream.local_addr().map(|a| a.port().to_string()).unwrap_or_default();
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
    let mut reader = BufReader::new(&mut stream);
    let request_line = match read_line_limited(&mut reader, 16 * 1024) {
        Ok(s) => s,
        Err(e) if e == "__LINE_TOO_LONG__" => {
            send_response_full(&mut stream, false, 414, &[("Content-Type".into(),"text/plain; charset=utf-8".into())], b"414 URI Too Long")?;
            return Ok(());
        }
        Err(e) => return Err(e),
    };

    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }

    let method = parts[0].to_string();
    let raw_uri = parts[1].to_string();
    let is_head = method == "HEAD";
    let allowed = ["GET","HEAD","POST","PUT","DELETE","PATCH","OPTIONS"];
    if !allowed.contains(&method.as_str()) {
        log_request(&method, &raw_uri, 405, started);
        send_response_full(&mut stream, is_head, 405, &[("Content-Type".into(),"text/plain; charset=utf-8".into()),("Allow".into(),"GET, HEAD, POST, PUT, DELETE, PATCH, OPTIONS".into())], b"405 Method Not Allowed")?;
        return Ok(());
    }
    if raw_uri.len() > 8192 {
        log_request(&method, &raw_uri, 414, started);
        send_response_full(&mut stream, is_head, 414, &[("Content-Type".into(),"text/plain; charset=utf-8".into())], b"414 URI Too Long")?;
        return Ok(());
    }
    if method == "OPTIONS" {
        log_request(&method, &raw_uri, 204, started);
        send_response_full(&mut stream, is_head, 204, &[("Allow".into(),"GET, HEAD, POST, PUT, DELETE, PATCH, OPTIONS".into()),("Content-Length".into(),"0".into())], b"")?;
        return Ok(());
    }

    // Baca HTTP Headers sampai baris kosong
    let mut content_length: usize = 0;
    let mut content_type = String::new();
    let mut cookie_header = String::new();
    let mut headers: Vec<(String, String)> = Vec::new();
    const MAX_HEADERS: usize = 100;
    const MAX_HEADER_BYTES: usize = 64 * 1024;
    let mut header_bytes = 0usize;
    loop {
        let header_line = match read_line_limited(&mut reader, 8 * 1024) {
            Ok(s) => s,
            Err(e) if e == "__LINE_TOO_LONG__" => {
                send_response_full(&mut stream, is_head, 431, &[("Content-Type".into(),"text/plain; charset=utf-8".into())], b"431 Request Header Fields Too Large")?;
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let trimmed = header_line.trim();
        if trimmed.is_empty() {
            break;
        }
        header_bytes += header_line.len();
        if header_bytes > MAX_HEADER_BYTES || headers.len() >= MAX_HEADERS {
            log_request(&method, &raw_uri, 431, started);
            send_response_full(&mut stream, is_head, 431, &[("Content-Type".into(),"text/plain; charset=utf-8".into())], b"431 Request Header Fields Too Large")?;
            return Ok(());
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_string();
            let val = v.trim().to_string();
            if key.eq_ignore_ascii_case("Content-Length") {
                content_length = val.parse().unwrap_or(0);
            } else if key.eq_ignore_ascii_case("Content-Type") {
                content_type = val.clone();
            } else if key.eq_ignore_ascii_case("Cookie") {
                cookie_header = val.clone();
            }
            headers.push((key, val));
        }
    }

    let accept_header = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("Accept")).map(|(_, v)| v.to_ascii_lowercase()).unwrap_or_default();
    let wants_json = accept_header.contains("application/json") && !accept_header.contains("text/html");

    // Baca HTTP Request Body jika ada (size limit)
    const MAX_BODY: usize = 8 * 1024 * 1024;
    let mut raw_body = String::new();
    let mut raw_body_bytes: Vec<u8> = Vec::new();
    if content_length > 0 {
        if content_length > MAX_BODY {
            log_request(&method, &raw_uri, 413, started);
            send_response_full(&mut stream, is_head, 413, &[("Content-Type".to_string(), "text/plain; charset=utf-8".to_string())], b"413 Payload Too Large")?;
            return Ok(());
        }
        raw_body_bytes = vec![0u8; content_length];
        reader.read_exact(&mut raw_body_bytes).map_err(|e| format!("Gagal membaca request body: {}", e))?;
        raw_body = String::from_utf8_lossy(&raw_body_bytes).into_owned();
    }

    let (raw_path, query_str) = match raw_uri.split_once('?') {
        Some((p, q)) => (p, q),
        None => (raw_uri.as_str(), ""),
    };

    let target_file = match resolve_safe_path(root_dir, raw_path) {
        Some(path) => path,
        None => {
            log_request(&method, &raw_uri, 403, started);
            send_error(&mut stream, is_head, wants_json, 403, "403 Forbidden", "Forbidden")?;
            return Ok(());
        }
    };

    if !target_file.exists() || !target_file.is_file() {
        log_request(&method, &raw_uri, 404, started);
        let msg = format!("File {} tidak ditemukan", raw_path);
        send_error(&mut stream, is_head, wants_json, 404, "404 Not Found", &msg)?;
        return Ok(());
    }

    let ext = target_file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");

    if ext == "rshp" {
        let source = fs::read_to_string(&target_file)
            .map_err(|e| format!("Gagal membaca file .rshp: {}", e))?;

        let get_array = parse_query_string(query_str);
        let cookie_array = parse_cookie_header(&cookie_header);
        let (post_array, files_array) = if content_type.contains("application/x-www-form-urlencoded") {
            (parse_query_string(&raw_body), RadrArray::new())
        } else if content_type.contains("multipart/form-data") {
            parse_multipart(&content_type, &raw_body_bytes)
        } else if content_type.contains("application/json") {
            (json_body_to_array(&raw_body), RadrArray::new())
        } else {
            (RadrArray::new(), RadrArray::new())
        };

        let mut request_array = get_array.clone();
        for (k, v) in &post_array.entries {
            request_array.set(k.clone(), v.clone());
        }
        // Merge cookies into $_REQUEST (minimal GPC behavior).
        for (k, v) in &cookie_array.entries {
            request_array.set(k.clone(), v.clone());
        }
        let mut server_array = RadrArray::new();
        server_array.set(ArrayKey::Str("REQUEST_METHOD".to_string()), Value::String(method.clone()));
        server_array.set(ArrayKey::Str("REQUEST_URI".to_string()), Value::String(raw_uri.clone()));
        let (path_only, q_only) = raw_uri.split_once('?').unwrap_or((raw_uri.as_str(), ""));
        server_array.set(ArrayKey::Str("SCRIPT_NAME".to_string()), Value::String(path_only.to_string()));
        server_array.set(ArrayKey::Str("PHP_SELF".to_string()), Value::String(path_only.to_string()));
        server_array.set(ArrayKey::Str("QUERY_STRING".to_string()), Value::String(q_only.to_string()));
        server_array.set(ArrayKey::Str("CONTENT_TYPE".to_string()), Value::String(content_type.clone()));
        server_array.set(ArrayKey::Str("CONTENT_LENGTH".to_string()), Value::String(content_length.to_string()));
        server_array.set(ArrayKey::Str("REMOTE_ADDR".to_string()), Value::String(remote_addr.clone()));
        server_array.set(ArrayKey::Str("SERVER_PORT".to_string()), Value::String(server_port.clone()));
        server_array.set(ArrayKey::Str("SERVER_PROTOCOL".to_string()), Value::String("HTTP/1.1".to_string()));
        server_array.set(ArrayKey::Str("DOCUMENT_ROOT".to_string()), Value::String(root_dir.display().to_string()));
        server_array.set(ArrayKey::Str("RAW_BODY".to_string()), Value::String(raw_body.clone()));
        server_array.set(ArrayKey::Str("SCRIPT_FILENAME".to_string()), Value::String(target_file.display().to_string()));
        // expose headers as HTTP_*
        for (k,v) in &headers {
            let name = "HTTP_".to_string() + &k.to_uppercase().replace('-', "_");
            server_array.set(ArrayKey::Str(name), Value::String(v.clone()));
        }

        match execute_radr_web(
            &source,
            &target_file,
            get_array,
            post_array,
            request_array,
            cookie_array,
            files_array,
            server_array,
            cookie_header.clone(),
        ) {
            Ok((status, mut headers, body)) => {
                log_request(&method, &raw_uri, status, started);
                if !headers
                    .iter()
                    .any(|(k, _)| k.eq_ignore_ascii_case("Content-Type"))
                {
                    headers.push((
                        "Content-Type".to_string(),
                        "text/html; charset=utf-8".to_string(),
                    ));
                }
                send_response_full(&mut stream, is_head, status, &headers, body.as_bytes())?;
            }
            Err(err_msg) => {
                log_request(&method, &raw_uri, 500, started);
                eprintln!("{}", err_msg);
                if wants_json {
                    send_response_full(
                        &mut stream,
                        is_head,
                        500,
                        &[("Content-Type".to_string(), "application/json; charset=utf-8".to_string())],
                        format!("{{\"error\":\"Internal Server Error\",\"message\":\"{}\"}}", escape_json(&err_msg)).as_bytes(),
                    )?;
                } else {
                    let error_html = format!(
                        "<pre style=\"background:#1e1e1e;color:#ff6b6b;padding:16px;border-radius:6px;\">{}</pre>",
                        escape_html(&err_msg)
                    );
                    send_response_full(
                        &mut stream,
                        is_head,
                        500,
                        &[("Content-Type".to_string(), "text/html; charset=utf-8".to_string())],
                        error_html.as_bytes(),
                    )?;
                }
            }
        }
    } else {
        let meta = fs::metadata(&target_file).ok();
        let mtime = meta.as_ref().and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs()).unwrap_or(0);
        let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let etag = format!("W/\"{}-{}\"", len, mtime);
        let inm = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("If-None-Match")).map(|(_, v)| v.trim().to_string());
        let ims = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("If-Modified-Since"))
            .and_then(|(_, v)| http_date_to_unix(v.trim()));
        let not_modified = inm.as_deref().map(|v| v == etag).unwrap_or(false) || ims.map(|t| t >= mtime as i64).unwrap_or(false);
        if not_modified {
            log_request(&method, &raw_uri, 304, started);
            send_response_full(&mut stream, is_head, 304, &[("ETag".to_string(), etag), ("Cache-Control".to_string(), "no-cache".to_string())], b"")?;
        } else {
            log_request(&method, &raw_uri, 200, started);
            let bytes = fs::read(&target_file)
                .map_err(|e| format!("Gagal membaca file statis: {}", e))?;
            let mime = detect_mime_type(ext);
            send_response_full(
                &mut stream,
                is_head,
                200,
                &[("Content-Type".to_string(), mime.to_string()), ("ETag".to_string(), etag), ("Cache-Control".to_string(), "no-cache".to_string())],
                &bytes,
            )?;
        }
    }

    Ok(())
}

type WebExecResult = Result<(u16, Vec<(String, String)>, String), String>;

#[allow(clippy::too_many_arguments)]
fn execute_radr_web(
    source: &str,
    script_path: &Path,
    get_vars: RadrArray,
    post_vars: RadrArray,
    request_vars: RadrArray,
    cookie_vars: RadrArray,
    files_vars: RadrArray,
    server_vars: RadrArray,
    cookie_header: String,
) -> WebExecResult {
    let mut lexer = Lexer::new(source);
    let tokens = lexer.tokenize()?;

    let mut parser = Parser::new(tokens);
    let ast = parser.parse()?;

    let mut interpreter = Interpreter::new();
    interpreter.set_current_file(script_path);
    interpreter.set_global("_GET", Value::Array(get_vars));
    interpreter.set_global("_POST", Value::Array(post_vars));
    interpreter.set_global("_REQUEST", Value::Array(request_vars));
    interpreter.set_global("_COOKIE", Value::Array(cookie_vars));
    interpreter.set_global("_FILES", Value::Array(files_vars));
    interpreter.set_global("_SERVER", Value::Array(server_vars));
    // load session from cookie (file-backed)
    let sid = cookie_get(&cookie_header, "RSHPSESSID").filter(|id| is_valid_session_id(id));
    if let Some(ref id) = sid {
        interpreter.session_id = Some(id.clone());
        if let Some(map) = load_session_file(id) {
            let mut arr = RadrArray::new();
            for (k,v) in map { arr.set(ArrayKey::Str(k), v); }
            interpreter.set_global("_SESSION", Value::Array(arr));
        } else {
            interpreter.set_global("_SESSION", Value::Array(RadrArray::new()));
        }
    } else {
        interpreter.set_global("_SESSION", Value::Array(RadrArray::new()));
    }

    let mut result = match interpreter.run(&ast) {
        Ok(output) => (interpreter.response_status, interpreter.response_headers.clone(), output),
        Err(e) if e == "__RADR_EXIT__" => (interpreter.response_status, interpreter.response_headers.clone(), interpreter.output.clone()),
        Err(e) => return Err(e),
    };

    // handle session_regenerate_id marker
    let mut regenerate = false;
    result.1.retain(|(k,_v)| {
        if k.eq_ignore_ascii_case("X-RSHP-Session-Regenerate") { regenerate = true; false } else { true }
    });

    // persist / destroy / regenerate session
    if interpreter.session_destroyed {
        if let Some(ref id) = interpreter.session_id {
            delete_session_file(id);
            result.1.push(("Set-Cookie".to_string(), "RSHPSESSID=deleted; Path=/; Max-Age=0; HttpOnly; SameSite=Lax".to_string()));
        }
    } else if interpreter.session_started {
        if regenerate {
            // data was moved (or dropped) to the new id; remove the old file either way
            if let Some(ref old_sid) = sid { delete_session_file(old_sid); }
            // always issue new cookie on regenerate
            if let Some(ref id) = interpreter.session_id {
                result.1.retain(|(k,v)| !(k.eq_ignore_ascii_case("Set-Cookie") && v.starts_with("RSHPSESSID=")));
                result.1.push(("Set-Cookie".to_string(), format!("RSHPSESSID={}; Path=/; HttpOnly; SameSite=Lax", id)));
            }
        }
        if interpreter.session_id.is_none() {
            interpreter.session_id = Some(interpreter_new_session_id());
        }
        if let Some(ref id) = interpreter.session_id {
            if let Ok(Value::Array(arr)) = interpreter.get_var("_SESSION") {
                let map: HashMap<String, Value> = arr.entries.into_iter().map(|(k,v)| match k { ArrayKey::Str(s)=>(s,v), ArrayKey::Int(i)=>(i.to_string(),v) }).collect();
                save_session_file(id, &map);
            }
            let has_cookie = cookie_get(&cookie_header, "RSHPSESSID").is_some();
            let has_set = result.1.iter().any(|(k,v)| k.eq_ignore_ascii_case("Set-Cookie") && v.contains("RSHPSESSID="));
            if !has_cookie && !has_set {
                result.1.push(("Set-Cookie".to_string(), format!("RSHPSESSID={}; Path=/; HttpOnly; SameSite=Lax", id)));
            }
        }
    }
    Ok(result)
}

fn resolve_safe_path(root_dir: &Path, raw_path: &str) -> Option<PathBuf> {
    let trimmed = raw_path.trim_start_matches('/');
    let mut full_path = root_dir.to_path_buf();

    for component in Path::new(trimmed).components() {
        match component {
            Component::Normal(part) => full_path.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }

    // Canonicalisasi root & target: tolak symlink yang keluar dari document root.
    let canon_root = fs::canonicalize(root_dir).ok()?;
    let target = if full_path.exists() {
        fs::canonicalize(&full_path).ok()?
    } else {
        // Path belum ada: canonicalize ancestor terdekat yang ada, lalu
        // pastikan tidak keluar dari root lewat symlink di ancestor tsb.
        let mut ancestor = full_path.clone();
        while !ancestor.exists() {
            if !ancestor.pop() { return None; }
        }
        let canon_ancestor = fs::canonicalize(&ancestor).ok()?;
        let missing = full_path.strip_prefix(&ancestor).ok()?;
        let joined = canon_ancestor.join(missing);
        if joined.starts_with(&canon_root) { return Some(joined); }
        return None;
    };
    if !target.starts_with(&canon_root) {
        return None;
    }

    if target.is_dir() {
        let index_radr = target.join("index.rshp");
        if index_radr.exists() {
            return Some(index_radr);
        }
        let index_html = target.join("index.html");
        if index_html.exists() {
            return Some(index_html);
        }
    }

    Some(target)
}

fn parse_cookie_header(raw: &str) -> RadrArray {
    let mut arr = RadrArray::new();
    if raw.is_empty() { return arr; }
    for part in raw.split(';') {
        let part = part.trim();
        if part.is_empty() { continue; }
        let (k,v) = match part.split_once('=') { Some((k,v)) => (k.trim(), v.trim()), None => (part, "") };
        arr.set(ArrayKey::Str(k.to_string()), Value::String(v.to_string()));
    }
    arr
}

fn cookie_get(raw: &str, name: &str) -> Option<String> {
    for part in raw.split(';') {
        let part = part.trim();
        if let Some((k,v)) = part.split_once('=') && k.trim() == name { return Some(v.trim().to_string()); }
    }
    None
}

fn is_valid_session_id(id: &str) -> bool {
    let len = id.len();
    (16..=128).contains(&len) && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn session_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("RSHP_SESSION_DIR") && !dir.trim().is_empty() {
        return PathBuf::from(dir);
    }
    std::env::temp_dir().join("rshp_sessions")
}

fn session_file_path(id: &str) -> PathBuf {
    let safe: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c=='-' || *c=='_').collect();
    session_dir().join(format!("{}.json", safe))
}

fn load_session_file(id: &str) -> Option<HashMap<String, Value>> {
    let path = session_file_path(id);
    let data = fs::read_to_string(path).ok()?;
    let parsed: serde_json::Value = serde_json::from_str(&data).ok()?;
    let obj = parsed.as_object()?;
    let mut map = HashMap::new();
    for (k,v) in obj {
        map.insert(k.clone(), json_to_value(v));
    }
    Some(map)
}

fn save_session_file(id: &str, map: &HashMap<String, Value>) {
    let dir = session_dir();
    let _ = fs::create_dir_all(&dir);
    let mut obj = serde_json::Map::new();
    for (k,v) in map { obj.insert(k.clone(), value_to_json(v)); }
    let _ = fs::write(session_file_path(id), serde_json::Value::Object(obj).to_string());
}

fn delete_session_file(id: &str) {
    let _ = fs::remove_file(session_file_path(id));
}

fn interpreter_new_session_id() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::getrandom(&mut bytes).is_ok() {
        return bytes.iter().map(|b| format!("{:02x}", b)).collect();
    }
    format!("{:016x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64)
}

fn value_to_json(v: &Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Int(i) => serde_json::json!(*i),
        Value::Float(f) => serde_json::json!(*f),
        Value::String(s) => serde_json::Value::String(s.clone()),
        Value::Array(a) => {
            // object-like if any string key
            let is_map = a.entries.iter().any(|(k,_)| matches!(k, ArrayKey::Str(_)));
            if is_map {
                let mut m = serde_json::Map::new();
                for (k,val) in &a.entries {
                    let key = match k { ArrayKey::Str(s)=>s.clone(), ArrayKey::Int(i)=>i.to_string() };
                    m.insert(key, value_to_json(val));
                }
                serde_json::Value::Object(m)
            } else {
                serde_json::Value::Array(a.entries.iter().map(|(_,v)| value_to_json(v)).collect())
            }
        }
        _ => serde_json::Value::String(v.to_radr_string()),
    }
}

fn json_to_value(v: &serde_json::Value) -> Value {
    match v {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => {
            if let Some(i)=n.as_i64() { Value::Int(i) } else { Value::Float(n.as_f64().unwrap_or(0.0)) }
        }
        serde_json::Value::String(s) => Value::String(s.clone()),
        serde_json::Value::Array(arr) => {
            let mut a = RadrArray::new();
            for item in arr { a.push(json_to_value(item)); }
            Value::Array(a)
        }
        serde_json::Value::Object(obj) => {
            let mut a = RadrArray::new();
            for (k,val) in obj { a.set(ArrayKey::Str(k.clone()), json_to_value(val)); }
            Value::Array(a)
        }
    }
}


fn json_body_to_array(raw: &str) -> RadrArray {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return RadrArray::new(); }
    match serde_json::from_str::<serde_json::Value>(trimmed) {
        Ok(serde_json::Value::Object(map)) => {
            let mut arr = RadrArray::new();
            for (k, v) in map { arr.set(ArrayKey::Str(k), json_to_value(&v)); }
            arr
        }
        _ => RadrArray::new(),
    }
}

fn parse_multipart(content_type: &str, body: &[u8]) -> (RadrArray, RadrArray) {
    let mut post = RadrArray::new();
    let mut files = RadrArray::new();
    let boundary = content_type.split(';').find_map(|p| {
        let p = p.trim();
        p.strip_prefix("boundary=").map(|b| b.trim_matches('"').to_string())
    });
    let Some(boundary) = boundary else { return (post, files); };
    let marker = format!("--{}", boundary).into_bytes();
    // split by boundary
    let mut pos = 0usize;
    let mut parts_seen = 0usize;
    const MAX_PARTS: usize = 200;
    while pos < body.len() {
        // find marker
        let Some(mpos) = find_bytes(body, &marker, pos) else { break; };
        let mut start = mpos + marker.len();
        if body.get(start) == Some(&b'-') && body.get(start+1) == Some(&b'-') { break; }
        if body.get(start) == Some(&b'\r') { start += 1; }
        if body.get(start) == Some(&b'\n') { start += 1; }
        // find next marker
        let Some(next) = find_bytes(body, &marker, start) else { break; };
        let mut end = next;
        if end >= 2 && body[end-2] == b'\r' && body[end-1] == b'\n' { end -= 2; }
        else if end >= 1 && body[end-1] == b'\n' { end -= 1; }
        let part = &body[start..end];
        // split headers/body
        let sep = find_bytes(part, b"\r\n\r\n", 0).map(|i| (i,4)).or_else(|| find_bytes(part, b"\n\n", 0).map(|i|(i,2)));
        if let Some((h_end, sep_len)) = sep {
            parts_seen += 1;
            if parts_seen > MAX_PARTS { break; }
            let headers = String::from_utf8_lossy(&part[..h_end]).to_string();
            let content = &part[h_end+sep_len..];
            let mut name = String::new();
            let mut filename: Option<String> = None;
            let mut part_ct = "text/plain".to_string();
            for line in headers.lines() {
                if let Some((k,v)) = line.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("Content-Disposition") {
                        for seg in v.split(';') {
                            let seg = seg.trim();
                            if let Some(n) = seg.strip_prefix("name=") { name = n.trim_matches('"').to_string(); }
                            if let Some(f) = seg.strip_prefix("filename=") { filename = Some(f.trim_matches('"').to_string()); }
                        }
                    } else if k.trim().eq_ignore_ascii_case("Content-Type") {
                        part_ct = v.trim().to_string();
                    }
                }
            }
            if let Some(fname) = filename {
                // save temp file
                let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
                let safe_name = fname.replace(['/', '\\'], "_");
                let tmp = std::env::temp_dir().join(format!("rshp_upload_{}_{}_{}", std::process::id(), unique, safe_name));
                let _ = fs::write(&tmp, content);
                let mut farr = RadrArray::new();
                farr.set(ArrayKey::Str("name".into()), Value::String(fname));
                farr.set(ArrayKey::Str("type".into()), Value::String(part_ct));
                farr.set(ArrayKey::Str("tmp_name".into()), Value::String(tmp.to_string_lossy().into_owned()));
                farr.set(ArrayKey::Str("error".into()), Value::Int(0));
                farr.set(ArrayKey::Str("size".into()), Value::Int(content.len() as i64));
                set_request_value(&mut files, &name, Value::Array(farr));
            } else {
                set_request_value(&mut post, &name, Value::String(String::from_utf8_lossy(content).into_owned()));
            }
        }
        pos = next;
    }
    (post, files)
}

fn find_bytes(hay: &[u8], needle: &[u8], start: usize) -> Option<usize> {
    if needle.is_empty() || start >= hay.len() { return None; }
    hay[start..].windows(needle.len()).position(|w| w == needle).map(|i| i + start)
}

fn set_request_value(arr: &mut RadrArray, key: &str, value: Value) {
    // minimal PHP-like: name[] appends, name[key] sets nested key (one level)
    if let Some(base) = key.strip_suffix("[]") {
        let mut existing = match arr.get(&ArrayKey::Str(base.to_string())) {
            Some(Value::Array(a)) => a.clone(),
            _ => RadrArray::new(),
        };
        existing.push(value);
        arr.set(ArrayKey::Str(base.to_string()), Value::Array(existing));
        return;
    }
    if let Some(open) = key.find('[') && key.ends_with(']') {
        let base = &key[..open];
        let inner = &key[open+1..key.len()-1];
        let mut existing = match arr.get(&ArrayKey::Str(base.to_string())) {
            Some(Value::Array(a)) => a.clone(),
            _ => RadrArray::new(),
        };
        if inner.is_empty() { existing.push(value); }
        else { existing.set(ArrayKey::Str(inner.to_string()), value); }
        arr.set(ArrayKey::Str(base.to_string()), Value::Array(existing));
        return;
    }
    arr.set(ArrayKey::Str(key.to_string()), value);
}

fn parse_query_string(query: &str) -> RadrArray {
    let mut arr = RadrArray::new();
    if query.is_empty() {
        return arr;
    }

    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (raw_k, raw_v) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        let key = url_decode(raw_k);
        let val = url_decode(raw_v);
        set_request_value(&mut arr, &key, Value::String(val));
    }

    arr
}

fn url_decode(input: &str) -> String {
    let replaced = input.replace('+', " ");
    let bytes = replaced.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(byte_val) = u8::from_str_radix(hex_str, 16)
        {
            out.push(byte_val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }

    String::from_utf8_lossy(&out).into_owned()
}

fn detect_mime_type(ext: &str) -> &'static str {
    match ext.to_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "application/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        _ => "application/octet-stream",
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn log_request(method: &str, uri: &str, status: u16, started: std::time::Instant) {
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    if std::env::var("RSHP_ACCESS_LOG").map(|v| v == "json").unwrap_or(false) {
        println!(
            "{{\"method\":\"{}\",\"uri\":\"{}\",\"status\":{},\"ms\":{:.2}}}",
            method.replace('"', "\\\""),
            uri.replace('"', "\\\""),
            status,
            ms
        );
    } else {
        println!("[{status}] {method} {uri} {ms:.1}ms");
    }
}

fn http_date_to_unix(s: &str) -> Option<i64> {
    // IMF-fixdate: "Sun, 06 Nov 1994 08:49:37 GMT"
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() < 5 { return None; }
    let day: i64 = parts[1].parse().ok()?;
    let month = match parts[2].to_ascii_lowercase().as_str() {
        "jan"=>1,"feb"=>2,"mar"=>3,"apr"=>4,"may"=>5,"jun"=>6,
        "jul"=>7,"aug"=>8,"sep"=>9,"oct"=>10,"nov"=>11,"dec"=>12,_=>return None,
    };
    let year: i64 = parts[3].parse().ok()?;
    let hms: Vec<&str> = parts[4].split(':').collect();
    if hms.len() != 3 { return None; }
    let (h, m, sec): (i64, i64, i64) = (hms[0].parse().ok()?, hms[1].parse().ok()?, hms[2].parse().ok()?);
    Some(php_mktime_pub(h, m, sec, month, day, year))
}

fn php_mktime_pub(h: i64, m: i64, s: i64, month: i64, day: i64, year: i64) -> i64 {
    // days since 1970-01-01 (Howard Hinnant algorithm)
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    days * 86400 + h * 3600 + m * 60 + s
}

fn status_text(code: u16) -> &'static str {
    match code {
        200 => "200 OK",
        201 => "201 Created",
        204 => "204 No Content",
        301 => "301 Moved Permanently",
        302 => "302 Found",
        304 => "304 Not Modified",
        400 => "400 Bad Request",
        401 => "401 Unauthorized",
        403 => "403 Forbidden",
        404 => "404 Not Found",
        405 => "405 Method Not Allowed",
        413 => "413 Payload Too Large",
        414 => "414 URI Too Long",
        415 => "415 Unsupported Media Type",
        422 => "422 Unprocessable Entity",
        429 => "429 Too Many Requests",
        431 => "431 Request Header Fields Too Large",
        500 => "500 Internal Server Error",
        503 => "503 Service Unavailable",
        _ => "500 Internal Server Error",
    }
}

fn escape_json(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t")
}

fn send_error(
    stream: &mut TcpStream,
    head_only: bool,
    wants_json: bool,
    status: u16,
    title: &str,
    message: &str,
) -> Result<(), String> {
    if wants_json {
        let body = format!("{{\"error\":\"{}\",\"message\":\"{}\"}}", escape_json(title), escape_json(message));
        send_response_full(stream, head_only, status, &[("Content-Type".to_string(), "application/json; charset=utf-8".to_string())], body.as_bytes())
    } else {
        let body = format!("<h1>{}</h1><p>{}</p>", escape_html(title), escape_html(message));
        send_response_full(stream, head_only, status, &[("Content-Type".to_string(), "text/html; charset=utf-8".to_string())], body.as_bytes())
    }
}

fn send_response_full(
    stream: &mut TcpStream,
    head_only: bool,
    status_code: u16,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<(), String> {
    let mut header_block = format!("HTTP/1.1 {}\r\n", status_text(status_code));
    for (k, v) in headers {
        header_block.push_str(&format!("{}: {}\r\n", k, v));
    }
    let has_len = headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Content-Length"));
    let has_conn = headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Connection"));
    if !has_len { header_block.push_str(&format!("Content-Length: {}\r\n", body.len())); }
    if !has_conn { header_block.push_str("Connection: close\r\n"); }
    header_block.push_str("\r\n");

    stream
        .write_all(header_block.as_bytes())
        .map_err(|e| format!("Gagal mengirim header: {}", e))?;
    if !head_only {
        stream
            .write_all(body)
            .map_err(|e| format!("Gagal mengirim body: {}", e))?;
    }
    stream
        .flush()
        .map_err(|e| format!("Gagal flush stream: {}", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_date_parses_epoch() {
        assert_eq!(http_date_to_unix("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(http_date_to_unix("Fri, 01 Jan 2027 00:00:00 GMT"), Some(1798761600));
        assert_eq!(http_date_to_unix("garbage"), None);
    }

    #[test]
    fn status_text_unknown_is_500() {
        assert_eq!(status_text(200), "200 OK");
        assert_eq!(status_text(418), "500 Internal Server Error");
    }

    #[test]
    fn escape_json_escapes_quotes_newlines() {
        assert_eq!(escape_json("a\"b\nc"), "a\\\"b\\nc");
    }

    #[test]
    fn resolve_safe_path_blocks_traversal() {
        let root = std::env::temp_dir();
        assert!(resolve_safe_path(&root, "/../../etc/passwd").is_none());
        assert!(resolve_safe_path(&root, "/index.rshp").is_some());
    }

    #[cfg(unix)]
    #[test]
    fn resolve_safe_path_blocks_symlink_escape() {
        let root = std::env::temp_dir().join(format!("rshp_sym_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/etc/passwd", root.join("leak.txt")).unwrap();

        assert!(resolve_safe_path(&root, "/leak.txt").is_none());
        // path yang belum ada di dalam root tetap lolos
        let normal = resolve_safe_path(&root, "/missing.txt");
        assert!(normal.is_some());
        let _ = fs::remove_dir_all(&root);
    }
}
