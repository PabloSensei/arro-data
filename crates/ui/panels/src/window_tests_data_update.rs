//! The update check and notification of Arro Data: the release comes from the Arro Data
//! assets and the notification names the product, without a real window and without the
//! network.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ui_kit::gpui;
use ui_kit::gpui::TestAppContext;
use workspace::AppInfo;

use crate::window_tests::{click, draw, open_sample_window, wait_for_signal};
use crate::window_tests_about::ENV_LOCK;

struct Server {
    address: std::net::SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    fn start(body: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let body = Arc::new(body);
        let thread = std::thread::spawn(move || {
            while !stopped.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => answer(stream, &body),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            address,
            stop,
            thread: Some(thread),
        }
    }

    fn url(&self) -> String {
        format!("http://{}/releases/latest", self.address)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

fn answer(mut stream: TcpStream, body: &str) {
    stream.set_nonblocking(false).ok();
    stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) if line.trim_end().is_empty() => break,
            Ok(_) => {}
        }
    }
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).ok();
    stream.write_all(body.as_bytes()).ok();
    stream.flush().ok();
}

/// Removes the update address variable when the test ends, even on a failed assertion.
struct UpdateUrlGuard;

impl Drop for UpdateUrlGuard {
    fn drop(&mut self) {
        // SAFETY: the test holds `ENV_LOCK` for as long as the variable is set.
        unsafe {
            std::env::remove_var("ARRO_UPDATE_URL");
        }
    }
}

fn release_body() -> String {
    let version = updater::parse_version("0.2.0").expect("a version");
    let archive = updater::archive_name_for_product(
        updater::Product::ArroData,
        &version,
        updater::Platform::current(),
    )
    .expect("a release platform of this build");
    format!(
        r#"{{"tag_name":"v0.2.0","name":"Arro Data 0.2.0","body":"Faster startup.","html_url":"https://example.test/release","prerelease":false,"draft":false,"assets":[
        {{"name":"{archive}","browser_download_url":"https://example.test/arro-data.zip"}},
        {{"name":"{archive}.sha256","browser_download_url":"https://example.test/arro-data.zip.sha256"}}
    ]}}"#
    )
}

#[ui_kit::gpui::test]
fn arro_data_offers_its_own_release_and_skip_is_remembered(cx: &mut TestAppContext) {
    let _env = ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let server = Server::start(release_body());
    // SAFETY: the lock keeps the other update tests out while the variable is changed.
    unsafe {
        std::env::set_var("ARRO_UPDATE_URL", server.url());
    }
    let _restore = UpdateUrlGuard;
    let (_, window) = open_sample_window(cx, "data-update");
    window
        .update(cx, |workspace, _, cx| {
            workspace.set_info(
                AppInfo {
                    name: "Arro Data",
                    version: "0.1.0",
                    updates: true,
                    ..AppInfo::default()
                },
                cx,
            )
        })
        .unwrap();
    window
        .update(cx, |workspace, window, cx| {
            workspace.run_command("app.check_updates", window, cx)
        })
        .unwrap();
    wait_for_signal(cx, "the update notification", |cx| {
        window
            .read_with(cx, |workspace, _| {
                workspace
                    .last_notification()
                    .is_some_and(|(title, _)| title.contains("Arro Data 0.2.0 is available"))
            })
            .unwrap()
    });
    draw(cx, window);
    let buttons = window
        .read_with(cx, |workspace, _| workspace.last_notification_buttons())
        .unwrap();
    let labels: Vec<String> = buttons.iter().map(ToString::to_string).collect();
    assert_eq!(
        labels,
        ["Update and Restart", "Release Notes", "Skip This Version"]
    );
    click(cx, window, "notification-action-skip");
    assert_eq!(
        window
            .read_with(cx, |workspace, _| workspace.skipped_version())
            .unwrap()
            .as_deref(),
        Some("0.2.0")
    );
}
