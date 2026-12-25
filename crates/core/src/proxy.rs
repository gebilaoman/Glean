//! 用户配置的网络代理：认地址、装到 HTTP client 上。
//!
//! 开启后全部请求都走代理，只有本机和局域网地址直连（本地的 Ollama 不受影响）。
//! 国内外分流交给代理工具自己的规则。

use std::time::Duration;

use reqwest::{ClientBuilder, NoProxy, Proxy, Url};

/// 始终直连的地址：本机、局域网、`.local` 主机名。
const DIRECT: &str =
    "localhost,local,127.0.0.0/8,::1,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,169.254.0.0/16";

const REACH_TIMEOUT: Duration = Duration::from_secs(3);

/// 把用户填的地址整理成 `协议://[用户:密码@]主机:端口`。错误直接给用户看。
///
/// - 没写协议按 HTTP 算（代理工具的混合端口都认）；
/// - 中文输入法打出来的全角句号、冒号改成半角；
/// - `socks5` 改成 `socks5h`：域名交给代理解析，本机的 DNS 可能被污染。
pub fn normalize(input: &str) -> Result<String, String> {
    let s: String = input
        .trim()
        .chars()
        .map(|c| match c {
            '。' | '．' => '.',
            '：' => ':',
            '／' => '/',
            c => c,
        })
        .collect();
    if s.is_empty() {
        return Err("请填写代理地址，例如 127.0.0.1:7890".into());
    }
    let (scheme, rest) = s.split_once("://").unwrap_or(("http", &s));
    let scheme = match scheme.to_ascii_lowercase().as_str() {
        "http" => "http",
        "https" => "https",
        "socks5" | "socks5h" => "socks5h",
        other => return Err(format!("不支持的代理协议 {other}，可以用 http 或 socks5")),
    };
    let authority = rest.split('/').next().unwrap_or_default();
    // 端口必填：漏写时 HTTP 会悄悄用 80，用户只会看到连不上
    let has_port = host_port(authority)
        .rsplit_once(':')
        .is_some_and(|(host, port)| !host.is_empty() && port.parse::<u16>().is_ok_and(|p| p > 0));
    let url = format!("{scheme}://{authority}");
    if !has_port || Url::parse(&url).is_err() || Proxy::all(&url).is_err() {
        return Err("代理地址不对，要写成 主机:端口，例如 127.0.0.1:7890".into());
    }
    Ok(url)
}

/// 去掉 `用户:密码@`，只留 `主机:端口`。
fn host_port(authority: &str) -> &str {
    authority.rsplit_once('@').map_or(authority, |(_, h)| h)
}

/// 给 client 装上代理。`url` 是 `normalize` 的结果；`None` 保持 reqwest 的默认行为
/// （环境变量、系统代理）。
pub fn apply(builder: ClientBuilder, url: Option<&str>) -> Result<ClientBuilder, String> {
    let Some(url) = url else { return Ok(builder) };
    let proxy = Proxy::all(url).map_err(|e| format!("代理地址不对：{e}"))?;
    Ok(builder.proxy(proxy.no_proxy(NoProxy::from_string(DIRECT))))
}

/// 代理的端口连不连得上。`url` 是 `normalize` 的结果。
pub async fn reach(url: &str) -> Result<(), String> {
    let addr = host_port(url.split_once("://").map_or(url, |(_, a)| a));
    match tokio::time::timeout(REACH_TIMEOUT, tokio::net::TcpStream::connect(addr)).await {
        Ok(Ok(_)) => Ok(()),
        _ => Err(format!("连不上代理 {addr}。请确认代理工具在运行，端口没有填错。")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn normalizes_what_users_type() {
        for (input, want) in [
            ("127.0.0.1:7890", "http://127.0.0.1:7890"),
            (" 127。0。0。1：7890 ", "http://127.0.0.1:7890"),
            ("HTTP://127.0.0.1:7890/", "http://127.0.0.1:7890"),
            ("http://proxy.lan:80", "http://proxy.lan:80"),
            ("socks5://127.0.0.1:7891", "socks5h://127.0.0.1:7891"),
            ("http://u:p@10.0.0.2:8080", "http://u:p@10.0.0.2:8080"),
            ("[::1]:7890", "http://[::1]:7890"),
        ] {
            assert_eq!(normalize(input).as_deref(), Ok(want), "{input}");
        }
    }

    #[test]
    fn rejects_bad_addresses() {
        for input in [
            "", "  ", "127.0.0.1", "7890", ":7890", "127.0.0.1:0", "127.0.0.1:99999",
            "[::1]", "ftp://127.0.0.1:21", "a b:7890",
        ] {
            assert!(normalize(input).is_err(), "{input:?} 应该被拒绝");
        }
    }

    /// 起一个对任何请求都回 `body` 的 HTTP 服务，返回它的端口。
    async fn serve(bind: &str, body: &'static str) -> u16 {
        let listener = TcpListener::bind(bind).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let _ = s.read(&mut [0u8; 4096]).await;
                let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
                let _ = s.write_all(format!("{head}{body}").as_bytes()).await;
            }
        });
        port
    }

    /// 外网请求走代理；本机地址直连，本地的 Ollama 不受影响。
    #[tokio::test]
    async fn proxies_remote_hosts_but_not_this_machine() {
        let proxy = serve("127.0.0.1:0", "proxy").await;
        let local = serve("127.0.0.1:0", "direct").await;
        let url = normalize(&format!("127.0.0.1:{proxy}")).unwrap();
        let client = apply(reqwest::Client::builder(), Some(&url)).unwrap().build().unwrap();
        let get = async |u: String| client.get(u).send().await.unwrap().text().await.unwrap();

        assert_eq!(get("http://example.invalid/".into()).await, "proxy");
        assert_eq!(get(format!("http://127.0.0.1:{local}/")).await, "direct");
        assert_eq!(get(format!("http://localhost:{local}/")).await, "direct");
        let local6 = serve("[::1]:0", "direct").await;
        assert_eq!(get(format!("http://[::1]:{local6}/")).await, "direct");
    }

    /// socks 要靠 reqwest 的 feature；没开的话这里建不出请求。
    #[tokio::test]
    async fn socks5_sends_the_hostname_to_the_proxy() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = normalize(&format!("socks5://{}", listener.local_addr().unwrap())).unwrap();
        let seen = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 256];
            let _ = s.read(&mut buf).await.unwrap();
            s.write_all(&[5, 0]).await.unwrap(); // 不用认证
            let n = s.read(&mut buf).await.unwrap();
            buf[..n].to_vec()
        });
        let client = apply(reqwest::Client::builder(), Some(&url)).unwrap().build().unwrap();
        let _ = client.get("http://example.invalid/").send().await;
        let request = seen.await.unwrap();
        assert_eq!(request[3], 3, "地址类型应该是域名");
        assert!(String::from_utf8_lossy(&request).contains("example.invalid"));
    }

    #[tokio::test]
    async fn reach_tells_whether_the_port_is_open() {
        let port = serve("127.0.0.1:0", "").await;
        assert!(reach(&format!("http://u:p@127.0.0.1:{port}")).await.is_ok());
        // 绑一下再放掉，拿到一个没人监听的端口
        let free = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        let err = reach(&format!("http://u:p@127.0.0.1:{free}")).await.unwrap_err();
        assert!(err.contains("连不上代理") && !err.contains("u:p"), "{err}");
    }
}
