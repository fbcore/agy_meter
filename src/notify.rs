//! Native Windows toast notifications (non-blocking, best-effort).

pub fn show_notification(title: &str, body: &str) {
    #[cfg(windows)]
    {
        let title = title.to_string();
        let body = body.to_string();
        let _ = std::thread::Builder::new()
            .name("agy-toast".to_string())
            .spawn(move || {
                use winrt_notification::{Duration, Toast};
                let _ = Toast::new(Toast::POWERSHELL_APP_ID)
                    .title(&title)
                    .text1(&body)
                    .duration(Duration::Short)
                    .show();
            });
    }
    #[cfg(not(windows))]
    {
        let _ = (title, body);
    }
}
