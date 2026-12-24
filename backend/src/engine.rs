//! Nginx 配置生成、版本切换与生效确认。
use crate::{
    App,
    error::{Error, Result},
    files,
    model::{Site, SiteKind},
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Duration,
};

/// 接管保留数据时实例目录会改名。即使当前版本是未入库的初始配置，
/// 也要在管理服务就绪前按新目录重新生成日志、控制套接字和站点路径。
pub fn restore_active_config(app: &App) -> Result<()> {
    let link = app.instance.join("current");
    let active = match std::fs::read_link(&link) {
        Ok(target) => {
            let id = target
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|id| {
                    uuid::Uuid::parse_str(id).is_ok() && target == Path::new("releases").join(id)
                })
                .ok_or_else(|| {
                    Error::bad(
                        "CONFIGURATION_ID_INVALID",
                        "当前配置链接无效，请检查保留数据",
                    )
                })?;
            Some(id.to_owned())
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let db = app.db()?;
    let releases = db.releases()?;
    if let Some(release) = releases
        .iter()
        .find(|r| Some(&r.id) == active.as_ref() && r.status == "applied")
    {
        render(app, &release.id, &release.sites, &release.performance)?;
        return Ok(());
    }

    // 首次成功发布前允许存在失败记录，但不能用空配置掩盖丢失的发布快照。
    if !db.sites()?.is_empty()
        || releases.iter().any(|r| r.status == "applied")
        || (active.is_some()
            && std::fs::read_dir(link.join("conf.d"))?
                .next()
                .transpose()?
                .is_some())
    {
        return Err(Error::bad(
            "ACTIVE_RELEASE_MISSING",
            "当前配置与网站发布记录不匹配，已停止启动以保护现有数据",
        ));
    }
    let id = active
        .clone()
        .unwrap_or_else(|| uuid::Uuid::now_v7().to_string());
    render(app, &id, &[], &db.performance()?)?;
    if active.is_none() {
        activate(&app.instance, &id)?;
    }
    Ok(())
}

/// 校验监听冲突与运行目录后生成完整配置版本。
pub fn render(
    app: &App,
    id: &str,
    sites: &[Site],
    performance: &crate::performance::Performance,
) -> Result<String> {
    let performance_directives = performance.directives()?;
    crate::model::validate_domains(sites)?;
    let release = app.instance.join("releases").join(id);
    std::fs::create_dir_all(&release)?;
    let mut listeners: BTreeMap<(std::net::IpAddr, u16), (Option<String>, Vec<String>)> =
        BTreeMap::new();
    for site in sites.iter().filter(|s| s.enabled) {
        site.validate()?;
        let mut addresses = vec![site.listen_ip];
        if site.ipv6_enabled {
            addresses.push(std::net::Ipv6Addr::UNSPECIFIED.into());
        }
        for address in addresses {
            let entry = listeners
                .entry((address, site.port))
                .or_insert((site.certificate_id.clone(), vec![]));
            // 同一 socket 不能混用 HTTP 与 HTTPS。
            if entry.0.is_some() != site.certificate_id.is_some() {
                return Err(Error::bad(
                    "LISTENER_PROTOCOL_CONFLICT",
                    "同一监听端口不能混用 HTTP 和 HTTPS",
                ));
            }
            for domain in &site.domains {
                if entry.1.contains(domain) {
                    return Err(Error::bad(
                        "LISTENER_DOMAIN_CONFLICT",
                        "同一监听端口存在重复域名",
                    ));
                }
                entry.1.push(domain.clone());
            }
        }
        if site.kind == SiteKind::Static
            && !files::resolve(&app.site_root(site), &site.run_dir, false)?.is_dir()
        {
            return Err(Error::with_params(
                "RUN_DIRECTORY_MISSING",
                format!("网站 {} 的运行目录不存在", site.name),
                json!({"name":site.name}),
            ));
        }
    }
    // 拒绝通配 IP 与同端口的具体 IP 混用，避免绑定语义歧义。
    for (ip, port) in listeners.keys() {
        if ip.is_unspecified()
            && listeners
                .keys()
                .any(|(other, p)| p == port && other != ip && other.is_ipv4() == ip.is_ipv4())
        {
            return Err(Error::bad(
                "LISTENER_ADDRESS_CONFLICT",
                "同端口不能混用通配 IP 和具体 IP",
            ));
        }
    }
    let logs = app.instance.join("logs/nginx");
    std::fs::create_dir_all(&logs)?;
    let socket = app.instance.join("logs/engine.sock");
    let mut config = format!(
        "user nginx;\nworker_processes auto;\npid /tmp/veydeck-nginx.pid;\nerror_log {}/error.log warn;\nevents {{ worker_connections 4096; }}\nhttp {{\ninclude /etc/nginx/mime.types;\ndefault_type application/octet-stream;\nserver_tokens off;\nsendfile on;\ndisable_symlinks on;\n{performance_directives}client_body_temp_path /tmp/veydeck-client-body;\nproxy_temp_path /tmp/veydeck-proxy;\nfastcgi_temp_path /tmp/veydeck-fastcgi;\nuwsgi_temp_path /tmp/veydeck-uwsgi;\nscgi_temp_path /tmp/veydeck-scgi;\nmap $http_upgrade $connection_upgrade {{ default upgrade; '' close; }}\nlog_format website escape=json '{{\"requestId\":\"$request_id\",\"time\":\"$time_iso8601\",\"remote\":\"$remote_addr\",\"method\":\"$request_method\",\"uri\":\"$request_uri\",\"status\":$status,\"host\":\"$host\",\"site\":\"$website_id\",\"revision\":\"{}\"}}';\nserver {{ listen unix:{}; set $website_id internal; access_log off; location = /revision {{ default_type text/plain; return 200 '{}'; }} location / {{ return 404; }} }}\n",
        logs.display(),
        id,
        socket.display(),
        id
    );
    let mut ipv6_options = BTreeSet::new();
    for ((ip, port), (cert, _)) in &listeners {
        if sites.iter().any(|s| {
            s.enabled
                && s.port == *port
                && (ip.is_ipv4() || s.ipv6_enabled)
                && s.domains.iter().any(|d| d == "0.0.0.0")
        }) {
            continue;
        }
        let address = std::net::SocketAddr::new(*ip, *port);
        let tls = if cert.is_some() { " ssl" } else { "" };
        let ipv6 = if ip.is_ipv6() {
            ipv6_options.insert(*port);
            " ipv6only=on"
        } else {
            ""
        };
        config.push_str(&format!("server {{ listen {address}{tls}{ipv6} default_server; server_name _; set $website_id default; access_log {}/access.log website;",logs.display()));
        if let Some(cert) = cert {
            config.push_str(&certificate_config(app, cert)?);
        }
        config.push_str("return 444; }\n");
    }
    std::fs::create_dir_all(release.join("conf.d"))?;
    config.push_str(&format!(
        "include {}/conf.d/*.conf;\n}}\n",
        release.display()
    ));
    let global_config = config;
    for site in sites.iter().filter(|s| s.enabled) {
        let mut config = String::new();
        let logs = app.instance.join("logs/sites").join(&site.directory);
        std::fs::create_dir_all(&logs)?;
        let address = std::net::SocketAddr::new(site.listen_ip, site.port);
        let default = if site.domains.iter().any(|d| d == "0.0.0.0") {
            " default_server"
        } else {
            ""
        };
        let names: Vec<_> = site
            .domains
            .iter()
            .filter(|d| *d != "0.0.0.0")
            .cloned()
            .collect();
        let names = if names.is_empty() {
            "_".into()
        } else {
            names.join(" ")
        };
        config.push_str(&format!("server {{\nlisten {address}{}{default};\nserver_name {};\nset $website_id '{}';\naccess_log {}/access.log website;\n",if site.certificate_id.is_some(){" ssl"}else{""},names,site.id,logs.display()));
        if site.ipv6_enabled {
            let tls = if site.certificate_id.is_some() {
                " ssl"
            } else {
                ""
            };
            // 每个 socket 只设置一次 ipv6only，避免多个 vhost 重复声明监听选项。
            let option = if ipv6_options.insert(site.port) {
                " ipv6only=on"
            } else {
                ""
            };
            config.push_str(&format!(
                "listen [::]:{}{tls}{option}{default};\n",
                site.port
            ));
        }
        config.push_str(&format!("error_log {}/error.log warn;\n", logs.display()));
        if let Some(cert) = &site.certificate_id {
            config.push_str(&certificate_config(app, cert)?);
        }
        if site.kind == SiteKind::Static {
            let run = files::resolve(&app.site_root(site), &site.run_dir, false)?;
            config.push_str(&format!("root '{}';\nindex index.html;\nerror_page 404 /404.html;\nlocation = /404.html {{ internal; }}\nlocation / {{ try_files $uri $uri/ {}; }}\n",run.display(),if site.spa{"/index.html"}else{"=404"}));
        } else {
            let url = reqwest::Url::parse(&site.upstream)
                .map_err(|_| Error::bad("PROXY_UPSTREAM_INVALID", "无效上游"))?;
            config.push_str(&format!("location / {{ proxy_pass {}; proxy_http_version 1.1; proxy_set_header Host $host; proxy_set_header X-Real-IP $remote_addr; proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for; proxy_set_header X-Forwarded-Proto $scheme; proxy_set_header Upgrade $http_upgrade; proxy_set_header Connection $connection_upgrade; proxy_connect_timeout 10s; proxy_read_timeout 60s; proxy_ssl_server_name on; proxy_ssl_name {}; proxy_ssl_verify on; proxy_ssl_trusted_certificate /etc/ssl/certs/ca-certificates.crt; }}\n",site.upstream,url.host_str().unwrap_or("")));
        }
        config.push_str(&site.advanced);
        config.push_str("\n}\n");
        files::atomic_write(
            &release
                .join("conf.d")
                .join(format!("{}.conf", site.directory)),
            config.as_bytes(),
        )?;
    }
    let config = global_config;
    files::atomic_write(&release.join("nginx.conf"), config.as_bytes())?;
    // 不把宿主机绝对路径或任意用户字段拼入执行命令。
    Ok(config)
}
/// 解析固定证书版本目录，不允许将用户路径写入 TLS 配置。
fn certificate_config(app: &App, id: &str) -> Result<String> {
    uuid::Uuid::parse_str(id)
        .map_err(|_| Error::bad("CERTIFICATE_DIRECTORY_ID_INVALID", "证书 ID 无效"))?;
    let root = app.instance.join("certificates").join(id);
    if !root.join("certificate.pem").is_file() || !root.join("key.pem").is_file() {
        return Err(Error::bad(
            "CERTIFICATE_REFERENCE_MISSING",
            "引用的证书不存在",
        ));
    }
    Ok(format!(
        "ssl_certificate {}; ssl_certificate_key {}; ssl_protocols TLSv1.2 TLSv1.3;\n",
        root.join("certificate.pem").display(),
        root.join("key.pem").display()
    ))
}
/// 通过临时符号链接原子切换当前配置版本。
pub fn activate(instance: &Path, id: &str) -> Result<()> {
    uuid::Uuid::parse_str(id)
        .map_err(|_| Error::bad("CONFIGURATION_ID_INVALID", "发布 ID 无效"))?;
    let temporary = instance.join(format!(".current-{}", uuid::Uuid::now_v7()));
    std::os::unix::fs::symlink(format!("releases/{id}"), &temporary)?;
    std::fs::rename(temporary, instance.join("current"))?;
    Ok(())
}
/// 读取当前配置指向的版本。
pub fn current(instance: &Path) -> Option<String> {
    std::fs::read_link(instance.join("current"))
        .ok()?
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
}
/// 调用固定 Agent 操作；开发模式不伪造成功。
pub async fn control(app: &App, action: &str, id: Option<&str>) -> Result<serde_json::Value> {
    let runtime = app.runtime.as_ref().ok_or_else(|| {
        Error::bad(
            "ENGINE_RUNTIME_UNAVAILABLE",
            "未连接 Agent Runtime，无法控制引擎",
        )
    })?;
    let response = runtime
        .request(
            reqwest::Method::POST,
            &format!("/api/v1/agent/suite-runtime/services/{action}"),
            Some(&json!({"revision":id})),
        )
        .await
        .map_err(|e| {
            Error::with_params(
                "ENGINE_CONTROL_FAILED",
                e.to_string(),
                json!({"reason":e.to_string()}),
            )
        })?;
    response.json().await.map_err(|e| {
        Error::with_params(
            "ENGINE_CONTROL_FAILED",
            e.to_string(),
            json!({"reason":e.to_string()}),
        )
    })
}
/// 确认正在响应请求的新 worker 已加载目标版本。
pub async fn confirm(app: &App, id: &str) -> Result<()> {
    for _ in 0..40 {
        let client = reqwest::Client::builder()
            .unix_socket(app.instance.join("logs/engine.sock"))
            .no_proxy()
            .timeout(Duration::from_millis(500))
            .build()
            .map_err(|e| {
                Error::with_params(
                    "ENGINE_CONTROL_FAILED",
                    e.to_string(),
                    json!({"reason":e.to_string()}),
                )
            })?;
        if let Ok(response) = client.get("http://localhost/revision").send().await
            && response.text().await.unwrap_or_default() == id
        {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Err(Error::bad(
        "ENGINE_CONFIRMATION_TIMEOUT",
        "引擎未确认加载新配置",
    ))
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use crate::store::{Release, Store};
    use std::{
        fs,
        sync::{Arc, Mutex},
    };

    /// 在模拟接管前后重新打开同一份数据库，避免测试依赖旧进程的内存状态。
    fn open(root: &Path, id: &str) -> App {
        let instance = root.join("instances").join(id);
        fs::create_dir_all(instance.join("state")).unwrap();
        let store = Store::open(&instance.join("state/websites.db")).unwrap();
        App {
            root: root.into(),
            instance,
            store: Mutex::new(store),
            runtime: None,
            publish_lock: Arc::new(tokio::sync::Mutex::new(())),
            file_lock: Mutex::new(()),
        }
    }

    /// 模拟卸载保留数据、重新安装后 Agent 将旧实例目录迁给新实例。
    fn adopt(app: App) -> App {
        let old = app.instance.clone();
        let root = app.root.clone();
        drop(app);
        fs::rename(old, root.join("instances/new")).unwrap();
        let app = open(&root, "new");
        restore_active_config(&app).unwrap();
        app
    }

    /// 没有发布历史的初始空配置也要重建所有绝对路径，并允许重复启动。
    #[test]
    fn adopt_initial_config() {
        let root = tempfile::tempdir().unwrap();
        let app = open(root.path(), "old");
        restore_active_config(&app).unwrap();
        let id = current(&app.instance).unwrap();
        let app = adopt(app);
        restore_active_config(&app).unwrap();
        let config = fs::read_to_string(app.instance.join("current/nginx.conf")).unwrap();
        assert_eq!(current(&app.instance), Some(id.clone()));
        assert!(!config.contains("/instances/old/"));
        for path in [
            "logs/nginx/error.log",
            "logs/engine.sock",
            &format!("releases/{id}/conf.d/*.conf"),
        ] {
            assert!(config.contains(&format!("/instances/new/{path}")));
        }
        assert!(app.db().unwrap().releases().unwrap().is_empty());
    }

    /// 已发布站点按生效快照恢复，保留文件、证书引用与原发布历史。
    #[test]
    fn adopt_published_site() {
        let root = tempfile::tempdir().unwrap();
        let app = open(root.path(), "old");
        let cert = uuid::Uuid::now_v7().to_string();
        let dir = app.instance.join("certificates").join(&cert);
        fs::create_dir_all(&dir).unwrap();
        for name in ["certificate.pem", "key.pem"] {
            fs::write(dir.join(name), "fixture").unwrap();
        }
        let site: Site = serde_json::from_value(json!({
            "id":uuid::Uuid::now_v7().to_string(), "revision":1, "name":"测试", "directory":"example.com",
            "domains":["example.com"], "enabled":true, "port":443, "kind":"static", "runDir":".",
            "spa":false, "upstream":"", "certificateId":cert, "advanced":""
        })).unwrap();
        let site_root = app.site_root(&site);
        files::initialize(&site_root).unwrap();
        fs::write(site_root.join("index.html"), "保留内容").unwrap();
        let release = Release {
            id: uuid::Uuid::now_v7().to_string(),
            status: "applied".into(),
            error: None,
            sites: vec![site],
            performance: Default::default(),
            previous: None,
            created_at: String::new(),
        };
        app.db().unwrap().commit(&release).unwrap();
        render(&app, &release.id, &release.sites, &release.performance).unwrap();
        activate(&app.instance, &release.id).unwrap();
        let app = adopt(app);
        let config =
            fs::read_to_string(app.instance.join("current/conf.d/example.com.conf")).unwrap();
        assert!(!config.contains("/instances/old/"));
        assert!(config.contains(&format!("/instances/new/certificates/{cert}/key.pem")));
        assert!(config.contains("/instances/new/logs/sites/example.com/"));
        assert_eq!(
            fs::read_to_string(site_root.join("index.html")).unwrap(),
            "保留内容"
        );
        assert_eq!(app.db().unwrap().releases().unwrap().len(), 1);
        assert_eq!(current(&app.instance), Some(release.id));
        app.db()
            .unwrap()
            .0
            .execute("DELETE FROM releases", [])
            .unwrap();
        assert!(restore_active_config(&app).is_err());
        assert_eq!(
            fs::read_to_string(app.instance.join("current/conf.d/example.com.conf")).unwrap(),
            config
        );
    }
}
