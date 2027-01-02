mod adblock;
mod background;
mod commands;
mod cookies;
mod downloads;
mod fetcher;
mod frames;
pub mod helplog;
mod outside;
mod platform;
mod proxy;
mod remote;
mod site;
#[cfg_attr(not(windows), allow(dead_code))] // only set up there
mod spill;
mod streams;
mod sync;
mod update;
mod views;

/// Windows: watched video goes to temporary files instead of filling the
/// memory, next to all that WebView2 needs.
#[cfg(windows)]
fn keep_watched_video(app: &tauri::AppHandle) {
    use tauri::Manager;
    let fetcher = app.state::<std::sync::Arc<fetcher::Fetcher>>();
    let max = fetcher.settings().disk_mb * 1024 * 1024;
    let made = app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())
        .and_then(|d| spill::Spill::new(&d.join("watched-video"), max).map_err(|e| e.to_string()));
    match made {
        Ok(s) => fetcher.use_spill(s),
        Err(e) => log::warn!("watched video: {e}"),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let context = tauri::generate_context!();
    let builder = tauri::Builder::default();
    #[cfg(not(target_os = "ios"))]
    let builder = builder.manage(remote::server::Server::default());
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    let builder = builder.manage(remote::phone::Phone::default());
    builder
        .manage(outside::Outside::default())
        .manage(streams::Registry::default())
        .manage(views::SiteTop::default())
        .manage(adblock::Adblock::default())
        .manage(background::SleepTimer::default())
        .manage(downloads::Downloads::default())
        .manage(sync::Sync::default())
        .manage(std::sync::Arc::new(fetcher::Fetcher::new(proxy::client())))
        .register_asynchronous_uri_scheme_protocol(proxy::SCHEME, proxy::handle)
        .setup(|app| {
            helplog::start(app.handle());
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }
            #[cfg(not(target_os = "ios"))]
            app.handle().plugin(tauri_plugin_dialog::init())?;
            #[cfg(windows)]
            keep_watched_video(app.handle());
            downloads::start(app.handle());
            views::create_main_window(app.handle())?;
            #[cfg(any(target_os = "macos", target_os = "ios", windows))]
            adblock::start(app.handle());
            frames::start(app.handle());
            #[cfg(windows)]
            platform::windows::start(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::navigate,
            commands::go_back,
            commands::go_forward,
            commands::reload,
            commands::show_site,
            commands::hold_site_media,
            commands::set_landscape,
            commands::set_adblock,
            commands::adblock_status,
            commands::set_theme,
            commands::set_immersive,
            commands::set_site_top,
            commands::system_volume,
            commands::set_system_volume,
            commands::dev_start_url,
            commands::dev_log,
            commands::set_network_settings,
            commands::player_closed,
            commands::page_info,
            commands::filler_info,
            #[cfg(not(target_os = "ios"))]
            remote::server::remote_set,
            #[cfg(not(target_os = "ios"))]
            remote::server::remote_status,
            #[cfg(not(target_os = "ios"))]
            remote::server::remote_forget,
            #[cfg(not(target_os = "ios"))]
            remote::server::remote_state,
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            remote::phone::remote_find,
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            remote::phone::remote_connect,
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            remote::phone::remote_code,
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            remote::phone::remote_press,
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            remote::phone::remote_leave,
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            remote::phone::remote_paired,
            commands::page_click,
            downloads::download_start,
            downloads::song_download,
            streams::song_list,
            downloads::download_key,
            downloads::download_list,
            downloads::download_pause,
            downloads::download_resume,
            downloads::download_remove,
            downloads::download_play,
            downloads::download_set_folder,
            downloads::download_choose_folder,
            streams::list_subtitles,
            streams::list_skips,
            outside::outside_skips,
            commands::site_url,
            streams::report_stream,
            streams::request_play,
            streams::list_streams,
            streams::play_stream,
            update::update_check,
            update::update_open,
            sync::sync_repo,
            sync::sync_start,
            sync::sync_now,
            sync::sync_stop,
            background::set_sleep_timer,
            background::set_site_background,
            background::stay_awake,
            commands::site_sleep,
            helplog::log_line,
            helplog::log_text,
            helplog::log_code,
            helplog::log_send,
        ])
        .run(context)
        .expect("error while running AnymePlayr");
}
