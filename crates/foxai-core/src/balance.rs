//! USD balance and prepaid minutes formatting (C7).
//!
//! Shared by `finalclues status`/`finalclues whoami`/`finalclues login` and the settings
//! window so the CLI and the app print the balance the same way. fox-api
//! reports the prepaid balance in integer US cents (it may be negative after
//! the last session's overrun) and `mins_left` in voice minutes (`-1` means
//! unlimited).

/// Format integer US cents as dollars with two decimals.
///
/// Zero and negative balances print as `$0.00`: the balance can only go below
/// zero after the last session's overrun, and it is never shown as a negative
/// amount.
pub fn format_dollars(cents: i64) -> String {
    if cents <= 0 {
        return "$0.00".to_owned();
    }
    format!("${}.{:02}", cents / 100, cents % 100)
}

/// The full one-line balance shown by `finalclues status`, `finalclues whoami` and after
/// `finalclues login`.
///
/// `mins_left` is `-1` for unlimited and `0` when the balance buys no minutes;
/// in that case the line says how to top up, linking the website account page
/// when `account_url` is configured.
pub fn balance_line(balance_cents: i64, mins_left: i64, account_url: Option<&str>) -> String {
    if mins_left < 0 {
        "Balance: unlimited".to_owned()
    } else if mins_left == 0 {
        let balance = format_dollars(balance_cents);
        match account_url {
            Some(url) => format!("Balance: {balance} — top up from $5: {url}"),
            None => format!("Balance: {balance} — top up from $5 — run `finalclues buy`."),
        }
    } else {
        format!(
            "Balance: {} (≈ {mins_left} min)",
            format_dollars(balance_cents)
        )
    }
}

/// The shorter balance label the settings window shows next to "Balance".
///
/// The account section has its own "Add credits" button, so the empty-balance
/// case only needs the top-up hint, not the URL.
pub fn balance_summary(balance_cents: i64, mins_left: i64) -> String {
    if mins_left < 0 {
        "unlimited".to_owned()
    } else if mins_left == 0 {
        format!("{} — top up from $5", format_dollars(balance_cents))
    } else {
        format!("{} (≈ {mins_left} min)", format_dollars(balance_cents))
    }
}

#[cfg(test)]
mod tests {
    use super::{balance_line, balance_summary, format_dollars};

    #[test]
    fn balance_line_covers_balance_unlimited_and_empty() {
        assert_eq!(
            balance_line(420, 52, Some("https://fox.example/account/")),
            "Balance: $4.20 (≈ 52 min)"
        );
        assert_eq!(balance_line(0, -1, None), "Balance: unlimited");
        assert_eq!(
            balance_line(0, 0, Some("https://fox.example/account/")),
            "Balance: $0.00 — top up from $5: https://fox.example/account/"
        );
        assert!(balance_line(0, 0, None).starts_with("Balance: $0.00 — top up from $5"));
        assert!(balance_line(0, 0, None).contains("`finalclues buy`"));
        // A negative balance prints as $0.00, not "-$0.05".
        assert!(balance_line(-5, 0, None).contains("Balance: $0.00"));
    }

    #[test]
    fn format_dollars_rounds_down_to_cents() {
        assert_eq!(format_dollars(420), "$4.20");
        assert_eq!(format_dollars(500), "$5.00");
        assert_eq!(format_dollars(5), "$0.05");
        assert_eq!(format_dollars(0), "$0.00");
        assert_eq!(format_dollars(-37), "$0.00");
    }

    #[test]
    fn balance_summary_matches_the_settings_wording() {
        assert_eq!(balance_summary(420, 52), "$4.20 (≈ 52 min)");
        assert_eq!(balance_summary(0, -1), "unlimited");
        assert_eq!(balance_summary(0, 0), "$0.00 — top up from $5");
        assert_eq!(balance_summary(-5, 0), "$0.00 — top up from $5");
    }
}
