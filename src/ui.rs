use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, List, ListItem, ListState, Paragraph, Row, Sparkline, Table},
};

use crate::{account::OrderSide, orderbook::Level, state::AppState};

const TEAL: Color = Color::Rgb(96, 253, 255);
const PINK: Color = Color::Rgb(253, 155, 149);

pub fn draw(frame: &mut Frame<'_>, state: &AppState) {
    if state.wallet_address.is_some() {
        let [header, body, account, chart, footer] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Min(6),
            Constraint::Length(9),
            Constraint::Length(4),
            Constraint::Length(2),
        ])
        .areas(frame.area());
        draw_header(frame, state, header);
        draw_market_body(frame, state, body);
        draw_account(frame, state, account);
        draw_chart(frame, state, chart);
        draw_footer(frame, state, footer);
    } else {
        let [header, body, chart, footer] = Layout::vertical([
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(7),
            Constraint::Length(2),
        ])
        .areas(frame.area());
        draw_header(frame, state, header);
        draw_market_body(frame, state, body);
        draw_chart(frame, state, chart);
        draw_footer(frame, state, footer);
    }
}

fn draw_market_body(frame: &mut Frame<'_>, state: &AppState, area: Rect) {
    let [markets, book] =
        Layout::horizontal([Constraint::Percentage(24), Constraint::Percentage(76)]).areas(area);
    draw_markets(frame, state, markets);
    draw_orderbook(frame, state, book);
}

fn draw_header(frame: &mut Frame<'_>, state: &AppState, area: Rect) {
    let market = state.markets.get(state.selected);
    let symbol = market
        .and_then(|entry| {
            entry
                .metadata
                .as_ref()
                .map(|metadata| metadata.symbol.as_str())
        })
        .or_else(|| market.map(|entry| entry.market.symbol()))
        .unwrap_or("—");
    let (index, mark) = state
        .snapshot
        .as_ref()
        .map(|snapshot| (snapshot.price.base_price, snapshot.price.mark_price))
        .unwrap_or_default();
    let stats = state
        .snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.stats.as_ref());
    let change = stats.map(|stats| stats.price_change_percentage * 100.0);
    let volume = stats.map(|stats| stats.volume_usd);
    let change_style = if change.is_none_or(|change| change >= 0.0) {
        Style::default().fg(TEAL)
    } else {
        Style::default().fg(PINK)
    };
    let change = change
        .map(|change| format!("{change:+.2}%"))
        .unwrap_or_else(|| "—".to_owned());
    let volume = volume
        .map(|volume| format!("${volume:.2}"))
        .unwrap_or_else(|| "—".to_owned());
    let line = Line::from(vec![
        Span::styled(
            format!(" {symbol} / USDC  "),
            Style::default().fg(TEAL).add_modifier(Modifier::BOLD),
        ),
        Span::raw(format!("Index ${index:.4}  Mark ${mark:.4}  24h ")),
        Span::styled(change, change_style),
        Span::raw(format!("  Volume {volume}")),
    ]);
    frame.render_widget(
        Paragraph::new(line).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Aftermath Perpetuals V2 "),
        ),
        area,
    );
}

fn draw_markets(frame: &mut Frame<'_>, state: &AppState, area: Rect) {
    let items: Vec<ListItem<'_>> = state
        .markets
        .iter()
        .map(|entry| {
            let symbol = entry
                .metadata
                .as_ref()
                .map(|metadata| metadata.symbol.as_str())
                .unwrap_or_else(|| entry.market.symbol());
            ListItem::new(format!(" {symbol:<10} ${:>10.2}", entry.market.index_price))
        })
        .collect();
    let mut list_state = ListState::default().with_selected(Some(state.selected));
    let list = List::new(items)
        .block(Block::default().borders(Borders::ALL).title(" Markets "))
        .highlight_style(
            Style::default()
                .fg(Color::Black)
                .bg(TEAL)
                .add_modifier(Modifier::BOLD),
        );
    frame.render_stateful_widget(list, area, &mut list_state);
}

fn draw_orderbook(frame: &mut Frame<'_>, state: &AppState, area: Rect) {
    let [bids, asks] =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(area);
    let (bid_levels, ask_levels) = state
        .snapshot
        .as_ref()
        .map(|snapshot| {
            (
                snapshot.orderbook.bids.as_slice(),
                snapshot.orderbook.asks.as_slice(),
            )
        })
        .unwrap_or_default();
    draw_side(frame, bids, " Bids ", bid_levels, TEAL);
    draw_side(frame, asks, " Asks ", ask_levels, PINK);
}

fn draw_side(frame: &mut Frame<'_>, area: Rect, title: &str, levels: &[Level], color: Color) {
    let rows = levels.iter().take(20).map(|level| {
        Row::new([
            Cell::from(format!("{:.6}", level.size)),
            Cell::from(format!("${:.4}", level.price)).style(Style::default().fg(color)),
        ])
    });
    let table = Table::new(
        rows,
        [Constraint::Percentage(45), Constraint::Percentage(55)],
    )
    .header(Row::new(["Size", "Price"]).style(Style::default().add_modifier(Modifier::BOLD)))
    .block(Block::default().borders(Borders::ALL).title(title));
    frame.render_widget(table, area);
}

fn draw_chart(frame: &mut Frame<'_>, state: &AppState, area: Rect) {
    let values = state
        .snapshot
        .as_ref()
        .map(|snapshot| normalize_chart(snapshot.candles.iter().map(|candle| candle.close)))
        .unwrap_or_default();
    frame.render_widget(
        Sparkline::default()
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .title(" 24h / 15m Close "),
            )
            .data(&values)
            .style(Style::default().fg(TEAL)),
        area,
    );
}

fn draw_account(frame: &mut Frame<'_>, state: &AppState, area: Rect) {
    let [summary, orders] =
        Layout::horizontal([Constraint::Percentage(58), Constraint::Percentage(42)]).areas(area);
    let wallet = state
        .wallet_address
        .as_deref()
        .map(truncate_wallet)
        .unwrap_or_else(|| "—".to_owned());
    let account_number = state
        .selected_account_cap()
        .map(|cap| cap.account_id.digits())
        .unwrap_or("—");
    let account_index = if state.account_caps.is_empty() {
        "—".to_owned()
    } else {
        format!(
            "{}/{}",
            state.selected_account + 1,
            state.account_caps.len()
        )
    };

    let mut lines = vec![Line::from(vec![
        Span::styled(format!(" {wallet}"), Style::default().fg(TEAL)),
        Span::raw(format!("  Account {account_number}  {account_index}")),
    ])];
    if let Some(account) = &state.account {
        lines.extend([
            Line::raw(format!(
                " Equity ${:.2}  Available {:.4} (${:.2})",
                account.total_equity_usd,
                account.available_collateral,
                account.available_collateral_usd
            )),
            metric_line(
                " Unrealized PnL",
                account.total_unrealized_pnl_usd,
                "Funding",
                account.total_unrealized_fundings_usd,
            ),
        ]);
        if let Some(position) = state.selected_position() {
            let side = if position.base_asset_amount >= 0.0 {
                "Long"
            } else {
                "Short"
            };
            lines.extend([
                metric_line(
                    " Position PnL",
                    position.unrealized_pnl_usd,
                    "Funding",
                    position.unrealized_fundings_usd,
                ),
                Line::raw(format!(
                    " Position {side} {:+.6}  Notional ${:.2}",
                    position.base_asset_amount, position.quote_asset_notional_amount
                )),
                Line::raw(format!(
                    " Entry ${:.4}  Liq ${:.4}  Leverage {:.2}x",
                    position.entry_price, position.liquidation_price, position.leverage
                )),
                Line::raw(format!(
                    " Margin {:.2}%  Collateral ${:.2}  Free ${:.2}",
                    position.margin_ratio * 100.0,
                    position.collateral_usd,
                    position.free_margin_usd
                )),
            ]);
        } else {
            lines.push(Line::raw(" No position in selected market"));
        }
    } else if let Some(error) = &state.account_error {
        lines.push(Line::styled(format!(" {error}"), Style::default().fg(PINK)));
    } else {
        lines.push(Line::raw(" Account data unavailable"));
    }
    frame.render_widget(
        Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title(" Account ")),
        summary,
    );

    let pending_orders = state
        .selected_position()
        .map(|position| position.pending_orders.as_slice())
        .unwrap_or_default();
    let rows = pending_orders.iter().take(5).map(|order| {
        let side = match order.side {
            OrderSide::Bid => "Bid",
            OrderSide::Ask => "Ask",
        };
        Row::new([
            Cell::from(order.order_id.digits().to_owned()),
            Cell::from(side),
            Cell::from(format!(
                "{}/{}",
                order.current_size.digits(),
                order.initial_size.digits()
            )),
        ])
    });
    frame.render_widget(
        Table::new(
            rows,
            [
                Constraint::Percentage(38),
                Constraint::Percentage(18),
                Constraint::Percentage(44),
            ],
        )
        .header(
            Row::new(["Order", "Side", "Remaining"])
                .style(Style::default().add_modifier(Modifier::BOLD)),
        )
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Pending Orders "),
        ),
        orders,
    );
}

fn metric_line(left_label: &str, left: f64, right_label: &str, right: f64) -> Line<'static> {
    let left_style = if left >= 0.0 {
        Style::default().fg(TEAL)
    } else {
        Style::default().fg(PINK)
    };
    let right_style = if right >= 0.0 {
        Style::default().fg(TEAL)
    } else {
        Style::default().fg(PINK)
    };
    Line::from(vec![
        Span::raw(left_label.to_owned()),
        Span::styled(format!(" {left:+.2}"), left_style),
        Span::raw(format!("  {right_label} ")),
        Span::styled(format!("{right:+.2}"), right_style),
    ])
}

fn truncate_wallet(address: &str) -> String {
    let chars: Vec<char> = address.chars().collect();
    if chars.len() <= 14 {
        return address.to_owned();
    }
    let prefix: String = chars[..8].iter().collect();
    let suffix: String = chars[chars.len() - 6..].iter().collect();
    format!("{prefix}…{suffix}")
}

fn draw_footer(frame: &mut Frame<'_>, state: &AppState, area: Rect) {
    let status = state.status.label();
    let error = state
        .last_error
        .as_deref()
        .or(state.account_error.as_deref())
        .map(|message| format!("  {message}"))
        .unwrap_or_default();
    let account_help = if state.account_caps.len() > 1 {
        "  a: account"
    } else {
        ""
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!(" {status}"), Style::default().fg(TEAL)),
            Span::styled(error, Style::default().fg(PINK)),
            Span::raw(format!("  ↑/↓ or j/k: market{account_help}  q: quit")),
        ])),
        area,
    );
}

fn normalize_chart(values: impl Iterator<Item = f64>) -> Vec<u64> {
    let values: Vec<f64> = values.filter(|value| value.is_finite()).collect();
    if values.is_empty() {
        return Vec::new();
    }
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let range = max - min;
    values
        .into_iter()
        .map(|value| {
            if range <= f64::EPSILON {
                50
            } else {
                (((value - min) / range) * 100.0).round() as u64
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::{
        account::{AccountPositionsResponse, OwnedAccountsResponse},
        market::MarketsResponse,
    };

    use super::*;

    #[test]
    fn chart_math_handles_flat_and_varying_series() {
        assert_eq!(normalize_chart([5.0, 5.0].into_iter()), vec![50, 50]);
        assert_eq!(
            normalize_chart([10.0, 15.0, 20.0].into_iter()),
            vec![0, 50, 100]
        );
    }

    #[test]
    fn truncates_wallet_identifiers() {
        assert_eq!(
            truncate_wallet("0x1111111111111111111111111111111111111111111111111111111111111111"),
            "0x111111…111111"
        );
        assert_eq!(truncate_wallet("0x1234"), "0x1234");
        assert_eq!(
            truncate_wallet("账户地址非常非常长abcdef"),
            "账户地址非常非常…abcdef"
        );
    }

    #[test]
    fn renders_account_layout_at_standard_terminal_height() {
        let markets: MarketsResponse =
            serde_json::from_str(include_str!("../tests/fixtures/markets.json")).unwrap();
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/accounts.json")).unwrap();
        let owned: OwnedAccountsResponse =
            serde_json::from_value(serde_json::json!({ "accountCaps": fixture["accountCaps"] }))
                .unwrap();
        let accounts: AccountPositionsResponse =
            serde_json::from_value(serde_json::json!({ "accounts": fixture["accounts"] })).unwrap();
        let mut state = AppState::new(markets.market_datas);
        state.configure_wallet(Some(owned.account_caps[0].wallet_address.clone()));
        state.set_account_caps(owned.account_caps);
        let (epoch, account_id) = state.begin_account_refresh().unwrap();
        assert!(state.apply_account_refresh(epoch, &account_id, Ok(accounts.accounts[0].clone())));

        let backend = ratatui::backend::TestBackend::new(100, 24);
        let mut terminal = ratatui::Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, &state)).unwrap();
        let rendered: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(rendered.contains("Account 42"));
        assert!(rendered.contains("Pending Orders"));
        assert!(rendered.contains("Liq $59000.0000"));
    }
}
