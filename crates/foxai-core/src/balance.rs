//! USD balance, credits and prepaid minutes formatting (C7).
//!
//! Shared by `finalclues status`/`finalclues whoami`/`finalclues login` and the settings
//! window so the CLI and the app print the balance the same way. fox-api
//! reports the prepaid balance in integer US cents (it may be negative after
//! the last session's overrun) and `mins_left` in voice minutes (`-1` means
//! unlimited).
//!
//! C7 v4 replaces dollars with **credits** everywhere the user sees a balance:
//! `GET /api/billing/rates` carries the `credits` buckets and the
//! `*_credits_per_min` rates. The dollar helpers stay for older servers that
//! only publish `balance_cents` / `*_cents_per_min`; callers prefer the credits
//! line when the server sent one and fall back to the dollar line otherwise.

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

/// Format an integer credit count with thousands separators (`2450` → `2,450`).
///
/// A negative count (a pack bucket in debt) is shown as `0`: like the dollar
/// balance it is never displayed as a negative amount.
pub fn format_credits(credits: i64) -> String {
    let value = credits.max(0);
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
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

/// The credits line (C7 v4): `Credits: 2,450 (≈ 306 min Assist · ≈ 816 min Notes)`.
///
/// `mins_assist` / `mins_notes` are the derived minutes left (`-1` unlimited);
/// `None` omits that hint. A zero balance with no minutes adds the top-up hint,
/// linking the website account page when `account_url` is configured.
pub fn credits_line(
    total: i64,
    mins_assist: Option<i64>,
    mins_notes: Option<i64>,
    account_url: Option<&str>,
) -> String {
    if mins_assist == Some(-1) {
        return "Credits: unlimited".to_owned();
    }
    let credits = format_credits(total);
    let mut hints = Vec::new();
    if let Some(minutes) = mins_assist.filter(|value| *value > 0) {
        hints.push(format!("≈ {minutes} min Assist"));
    }
    if let Some(minutes) = mins_notes.filter(|value| *value > 0) {
        hints.push(format!("≈ {minutes} min Notes"));
    }
    if hints.is_empty() && total <= 0 {
        return match account_url {
            Some(url) => format!("Credits: {credits} — top up from $5: {url}"),
            None => format!("Credits: {credits} — top up from $5 — run `finalclues buy`."),
        };
    }
    if hints.is_empty() {
        format!("Credits: {credits}")
    } else {
        format!("Credits: {credits} ({})", hints.join(" · "))
    }
}

/// The shorter credits label the settings window shows next to "Credits".
///
/// The account section has its own "Add credits" button, so the empty case only
/// needs the top-up hint, not the URL.
pub fn credits_summary(total: i64, mins_assist: Option<i64>) -> String {
    if mins_assist == Some(-1) {
        return "unlimited".to_owned();
    }
    let credits = format_credits(total);
    match mins_assist.filter(|value| *value > 0) {
        Some(minutes) => format!("{credits} credits (≈ {minutes} min Assist)"),
        None if total <= 0 => format!("{credits} credits — top up from $5"),
        None => format!("{credits} credits"),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        balance_line, balance_summary, credits_line, credits_summary, format_credits,
        format_dollars,
    };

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

    #[test]
    fn format_credits_groups_thousands_and_clamps_negatives() {
        assert_eq!(format_credits(0), "0");
        assert_eq!(format_credits(100), "100");
        assert_eq!(format_credits(2450), "2,450");
        assert_eq!(format_credits(1_000_000), "1,000,000");
        assert_eq!(format_credits(-5), "0");
    }

    #[test]
    fn credits_line_covers_hints_unlimited_and_empty() {
        assert_eq!(
            credits_line(
                2450,
                Some(306),
                Some(816),
                Some("https://fox.example/account/")
            ),
            "Credits: 2,450 (≈ 306 min Assist · ≈ 816 min Notes)"
        );
        // Only one mode's minutes.
        assert_eq!(
            credits_line(2450, Some(306), None, None),
            "Credits: 2,450 (≈ 306 min Assist)"
        );
        // Unlimited.
        assert_eq!(
            credits_line(0, Some(-1), Some(-1), None),
            "Credits: unlimited"
        );
        // No minutes and no credits: the top-up hint, with or without the URL.
        assert_eq!(
            credits_line(0, Some(0), Some(0), Some("https://fox.example/account/")),
            "Credits: 0 — top up from $5: https://fox.example/account/"
        );
        assert!(credits_line(0, None, None, None).contains("`finalclues buy`"));
        // Credits but no minutes hint.
        assert_eq!(credits_line(2450, None, None, None), "Credits: 2,450");
        // A negative pack bucket never shows as a negative total.
        assert!(credits_line(-5, Some(0), None, None).starts_with("Credits: 0"));
    }

    #[test]
    fn credits_summary_matches_the_settings_wording() {
        assert_eq!(
            credits_summary(2450, Some(306)),
            "2,450 credits (≈ 306 min Assist)"
        );
        assert_eq!(credits_summary(0, Some(-1)), "unlimited");
        assert_eq!(credits_summary(0, Some(0)), "0 credits — top up from $5");
        assert_eq!(credits_summary(100, None), "100 credits");
    }
}
