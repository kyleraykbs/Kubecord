//! The page that shows Discord's captcha, for whichever web view the
//! platform has.

/// The page holding the widget. Its answer goes back through the
/// `kubecord` script message handler (`window.webkit.messageHandlers`, which a
/// platform without WebKit provides itself): `token:…`, `expired` or `error:…`.
pub fn captcha_page(sitekey: &str, rqdata: Option<&str>, dark: bool) -> String {
    // JSON for the script, with `<` escaped so nothing can close the tag.
    let script_value = |json: Result<String, serde_json::Error>| {
        json.unwrap_or_else(|_| "null".to_owned())
            .replace('<', "\\u003c")
    };
    const PAGE: &str = r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<style>
  html, body { margin: 0; height: 100%; background: transparent; }
  body { display: flex; align-items: flex-start; justify-content: center; padding-top: 24px; box-sizing: border-box; }
</style>
<script>
  const SITEKEY = __SITEKEY__;
  const RQDATA = __RQDATA__;
  function send(message) { window.webkit.messageHandlers.kubecord.postMessage(message); }
  function ready() {
    const id = hcaptcha.render('captcha', {
      sitekey: SITEKEY,
      theme: '__THEME__',
      callback: function (token) { send('token:' + token); },
      'expired-callback': function () { send('expired'); },
      'error-callback': function (error) { send('error:' + error); },
    });
    if (RQDATA) { hcaptcha.setData(id, { rqdata: RQDATA }); }
  }
</script>
<script src="https://js.hcaptcha.com/1/api.js?render=explicit&onload=ready&recaptchacompat=off" async defer></script>
</head>
<body><div id="captcha"></div></body>
</html>
"#;
    PAGE.replace("__SITEKEY__", &script_value(serde_json::to_string(sitekey)))
        .replace("__RQDATA__", &script_value(serde_json::to_string(&rqdata)))
        .replace("__THEME__", if dark { "dark" } else { "light" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_embeds_its_values_safely() {
        let page = captcha_page("key\"</script>", Some("data"), true);
        assert!(
            page.contains(r#"const SITEKEY = "key\"\u003c/script>";"#),
            "{page}"
        );
        assert!(page.contains(r#"const RQDATA = "data";"#));
        assert!(page.contains("theme: 'dark'"));
        let page = captcha_page("key", None, false);
        assert!(page.contains("const RQDATA = null;"));
        assert!(page.contains("theme: 'light'"));
    }
}
