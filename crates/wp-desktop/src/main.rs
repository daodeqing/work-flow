#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod desktop {
    use std::path::Path;
    use std::ptr;

    use tao::dpi::LogicalSize;
    use tao::event::{Event, StartCause, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    use tao::window::{Icon as WindowIcon, WindowBuilder};
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{
        Icon as TrayIcon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };
    use wp_hub::cli::HubConfig;
    use wp_hub::{probe_existing_hub, start_hub_server, sys, RunningHub};
    use wry::{
        MemoryUsageLevel, WebContext, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows,
    };

    const ICON_32_RGBA: &[u8] = include_bytes!("../assets/icon_32.rgba");
    const WEBVIEW2_LOW_OVERHEAD_ARGS: &str = "\
        --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
        --enable-features=RemoveRedirectionBitmap \
        --autoplay-policy=no-user-gesture-required \
        --disable-background-networking \
        --renderer-process-limit=1 \
        --js-flags=--optimize-for-size";

    #[derive(Debug, Clone, Copy)]
    enum UserEvent {
        ShowWindow,
        HideWindow,
        OpenInBrowser,
        Quit,
    }

    struct SingleInstanceGuard(HANDLE);

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    CloseHandle(self.0);
                }
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn acquire_single_instance() -> Option<SingleInstanceGuard> {
        let mutex_name = to_wide("Local\\WorkPlatformDesktopSingleton");
        let handle = unsafe { CreateMutexW(ptr::null(), 0, mutex_name.as_ptr()) };
        if handle.is_null() {
            return Some(SingleInstanceGuard(ptr::null_mut()));
        }
        let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already {
            unsafe {
                CloseHandle(handle);
            }
            let title = to_wide("Work Flow");
            let mut hwnd = unsafe { FindWindowW(ptr::null(), title.as_ptr()) };
            if hwnd.is_null() {
                let legacy_title = to_wide("Work Platform");
                hwnd = unsafe { FindWindowW(ptr::null(), legacy_title.as_ptr()) };
            }
            if !hwnd.is_null() {
                unsafe {
                    ShowWindow(hwnd, SW_SHOW);
                    ShowWindow(hwnd, SW_RESTORE);
                    SetForegroundWindow(hwnd);
                }
            }
            None
        } else {
            Some(SingleInstanceGuard(handle))
        }
    }

    fn is_local_url(url: &str) -> bool {
        let lower = url.to_ascii_lowercase();
        lower.starts_with("http://127.0.0.1")
            || lower.starts_with("http://localhost")
            || lower.starts_with("https://127.0.0.1")
            || lower.starts_with("https://localhost")
    }

    fn start_or_attach_hub(
        rt: &tokio::runtime::Runtime,
        hub_cfg: HubConfig,
    ) -> Result<(String, Option<RunningHub>), String> {
        let host = hub_cfg.host.clone();
        let default_port = hub_cfg.port_override.unwrap_or(18420);

        match rt.block_on(start_hub_server(hub_cfg.clone())) {
            Ok(running) => {
                let url = running.url.clone();
                Ok((url, Some(running)))
            }
            Err(first_err) => {
                if let Some(existing_url) = rt.block_on(probe_existing_hub(&host, default_port)) {
                    return Ok((existing_url, None));
                }
                let mut fallback_cfg = hub_cfg;
                fallback_cfg.port_override = Some(0);
                let running = rt
                    .block_on(start_hub_server(fallback_cfg))
                    .map_err(|err| format!("{first_err}; fallback bind also failed: {err}"))?;
                let url = running.url.clone();
                Ok((url, Some(running)))
            }
        }
    }

    fn build_tray_icon(
        hub_url: &str,
        proxy: tao::event_loop::EventLoopProxy<UserEvent>,
    ) -> Result<tray_icon::TrayIcon, String> {
        let tray_menu = Menu::new();
        let show_item = MenuItem::new("显示窗口", true, None);
        let hide_item = MenuItem::new("隐藏到托盘", true, None);
        let browser_item = MenuItem::new("在浏览器中打开", true, None);
        let sep = PredefinedMenuItem::separator();
        let quit_item = MenuItem::new("退出 Work Flow", true, None);

        let show_id = show_item.id().clone();
        let hide_id = hide_item.id().clone();
        let browser_id = browser_item.id().clone();
        let quit_id = quit_item.id().clone();

        tray_menu
            .append_items(&[&show_item, &hide_item, &browser_item, &sep, &quit_item])
            .map_err(|e| format!("failed to build tray menu: {e}"))?;

        let menu_proxy = proxy.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if event.id == show_id {
                let _ = menu_proxy.send_event(UserEvent::ShowWindow);
            } else if event.id == hide_id {
                let _ = menu_proxy.send_event(UserEvent::HideWindow);
            } else if event.id == browser_id {
                let _ = menu_proxy.send_event(UserEvent::OpenInBrowser);
            } else if event.id == quit_id {
                let _ = menu_proxy.send_event(UserEvent::Quit);
            }
        }));

        let click_proxy = proxy;
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = event
            {
                let _ = click_proxy.send_event(UserEvent::ShowWindow);
            }
        }));

        let icon = TrayIcon::from_rgba(ICON_32_RGBA.to_vec(), 32, 32)
            .map_err(|e| format!("failed to load tray icon: {e}"))?;

        TrayIconBuilder::new()
            .with_menu(Box::new(tray_menu))
            .with_tooltip(format!("Work Flow ({hub_url})"))
            .with_icon(icon)
            .build()
            .map_err(|e| format!("failed to create tray icon: {e}"))
    }

    pub fn run() -> Result<(), String> {
        let Some(_instance_guard) = acquire_single_instance() else {
            return Ok(());
        };

        let hub_cfg = HubConfig::from_env_and_args().map_err(|e| e.to_string())?;
        let webview_dir = hub_cfg.data_dir.join("webview2");
        if !Path::new(&webview_dir).exists() {
            std::fs::create_dir_all(&webview_dir)
                .map_err(|e| format!("failed to create webview2 dir: {e}"))?;
        }

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("failed to start tokio runtime: {e}"))?;

        let (hub_url, mut owned_hub) = start_or_attach_hub(&rt, hub_cfg)?;

        let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
        let proxy = event_loop.create_proxy();

        let window_icon = WindowIcon::from_rgba(ICON_32_RGBA.to_vec(), 32, 32)
            .map_err(|e| format!("failed to load window icon: {e}"))?;

        let window = WindowBuilder::new()
            .with_title("Work Flow")
            .with_inner_size(LogicalSize::new(1320.0, 860.0))
            .with_min_inner_size(LogicalSize::new(960.0, 640.0))
            .with_visible(true)
            .with_window_icon(Some(window_icon))
            .build(&event_loop)
            .map_err(|e| format!("failed to create desktop window: {e}"))?;

        let mut web_context = WebContext::new(Some(webview_dir));
        let webview = WebViewBuilder::with_web_context(&mut web_context)
            .with_url(&hub_url)
            .with_additional_browser_args(WEBVIEW2_LOW_OVERHEAD_ARGS)
            .with_background_color((247, 248, 250, 255))
            .with_clipboard(true)
            .with_devtools(cfg!(debug_assertions))
            .with_new_window_req_handler(|url| {
                if is_local_url(&url) {
                    true
                } else {
                    if url.starts_with("http://") || url.starts_with("https://") {
                        let _ = sys::open_browser_url(&url);
                    }
                    false
                }
            })
            .build(&window)
            .map_err(|e| format!("failed to create WebView2 instance: {e}"))?;

        let mut webview = Some(webview);
        let mut tray = build_tray_icon(&hub_url, proxy).ok();
        let minimize_to_tray = wp_hub::cli::is_truthy_env("WP_DESKTOP_MINIMIZE_TO_TRAY");
        let mut webview_hidden = false;
        let mut low_memory_mode = false;

        event_loop.run(move |event, _, control_flow| {
            let _keep_instance = &_instance_guard;
            *control_flow = ControlFlow::Wait;

            match event {
                Event::NewEvents(StartCause::Init) => {
                    window.set_visible(true);
                    window.set_focus();
                }
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => {
                    if minimize_to_tray && tray.is_some() {
                        if let Some(wv) = webview.as_ref() {
                            let _ = wv.set_visible(false);
                            let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
                        }
                        webview_hidden = true;
                        low_memory_mode = true;
                        window.set_visible(false);
                    } else {
                        webview.take();
                        tray.take();
                        if let Some(hub) = owned_hub.take() {
                            let _ = rt.block_on(hub.shutdown());
                        }
                        *control_flow = ControlFlow::Exit;
                    }
                }
                Event::WindowEvent {
                    event: WindowEvent::Resized(_) | WindowEvent::Focused(true),
                    ..
                } => {
                    if window.is_minimized() {
                        if !low_memory_mode {
                            if let Some(wv) = webview.as_ref() {
                                let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
                            }
                            low_memory_mode = true;
                        }
                    } else if window.is_visible() {
                        let Some(wv) = webview.as_ref() else {
                            return;
                        };
                        if low_memory_mode {
                            let _ = wv.set_memory_usage_level(MemoryUsageLevel::Normal);
                            low_memory_mode = false;
                        }
                        if webview_hidden {
                            let _ = wv.set_visible(true);
                            webview_hidden = false;
                        }
                    }
                }
                Event::UserEvent(UserEvent::ShowWindow) => {
                    window.set_visible(true);
                    window.set_minimized(false);
                    if let Some(wv) = webview.as_ref() {
                        if low_memory_mode {
                            let _ = wv.set_memory_usage_level(MemoryUsageLevel::Normal);
                            low_memory_mode = false;
                        }
                        if webview_hidden {
                            let _ = wv.set_visible(true);
                            webview_hidden = false;
                        }
                    }
                    window.set_focus();
                }
                Event::UserEvent(UserEvent::HideWindow) => {
                    if let Some(wv) = webview.as_ref() {
                        let _ = wv.set_visible(false);
                        let _ = wv.set_memory_usage_level(MemoryUsageLevel::Low);
                    }
                    webview_hidden = true;
                    low_memory_mode = true;
                    window.set_visible(false);
                }
                Event::UserEvent(UserEvent::OpenInBrowser) => {
                    let _ = sys::open_browser_url(&hub_url);
                }
                Event::UserEvent(UserEvent::Quit) => {
                    webview.take();
                    tray.take();
                    if let Some(hub) = owned_hub.take() {
                        let _ = rt.block_on(hub.shutdown());
                    }
                    *control_flow = ControlFlow::Exit;
                }
                _ => {}
            }
        });
    }
}

#[cfg(windows)]
fn main() {
    if let Err(err) = desktop::run() {
        eprintln!("Work Flow desktop error: {err}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
#[tokio::main]
async fn main() {
    use wp_hub::cli::HubConfig;
    use wp_hub::start_hub_server;

    let hub_cfg = HubConfig::from_env_and_args().unwrap_or_else(|err| {
        eprintln!("Work Flow error: {err}");
        std::process::exit(1);
    });
    let running = start_hub_server(hub_cfg).await.unwrap_or_else(|err| {
        eprintln!("Work Flow error: {err}");
        std::process::exit(1);
    });
    eprintln!("Work Flow listening on {}", running.url);
    let _ = tokio::signal::ctrl_c().await;
    let _ = running.shutdown().await;
}
