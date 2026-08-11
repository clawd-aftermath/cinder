use std::time::Duration;

use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use futures_util::StreamExt;
use tokio::{sync::mpsc, task::JoinHandle};

use crate::{
    account::Account,
    bigint::WireBigInt,
    client::NativeClient,
    config::Config,
    error::Error,
    state::{AppState, MarketSummary},
    ui,
    ws::{StreamEvent, StreamEventKind, stream_market},
};

pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_env()?;
    let wallet_address = config.wallet_address().map(str::to_owned);
    let client = NativeClient::new(config)?;
    let markets = client.discover_mainnet_usdc_markets().await?;
    if markets.is_empty() {
        return Err(Error::Config("no mainnet USDC markets were returned".to_owned()).into());
    }
    let mut state = AppState::new(markets);
    state.configure_wallet(wallet_address);
    initialize_account_state(&client, &mut state).await;
    let mut terminal = ratatui::init();
    let result = run_loop(&mut terminal, client, &mut state).await;
    ratatui::restore();
    result.map_err(Into::into)
}

async fn run_loop(
    terminal: &mut ratatui::DefaultTerminal,
    client: NativeClient,
    state: &mut AppState,
) -> Result<(), Error> {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut account_task: Option<AccountRefreshTask> = None;
    let (summary_tx, mut summary_rx) = mpsc::unbounded_channel();
    state.begin_stream();
    let mut stream_task = spawn_selected_stream(&client, state, &tx);
    let mut summary_task = spawn_selected_summary(&client, state, &summary_tx);
    let mut events = EventStream::new();
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut account_tick = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(10),
        Duration::from_secs(10),
    );
    account_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut ctrl_c = Box::pin(tokio::signal::ctrl_c());
    let mut terminate = Box::pin(termination_signal());
    terminal.draw(|frame| ui::draw(frame, state))?;

    loop {
        tokio::select! {
            _ = tick.tick() => {
                terminal.draw(|frame| ui::draw(frame, state))?;
            }
            event = events.next() => {
                let Some(Ok(Event::Key(key))) = event else { continue };
                if key.kind != KeyEventKind::Press { continue; }
                if is_exit_key(&key) { break; }
                match key.code {
                    KeyCode::Down | KeyCode::Char('j') if state.move_selection(1) => {
                        stream_task.abort();
                        summary_task.abort();
                        state.begin_stream();
                        stream_task = spawn_selected_stream(&client, state, &tx);
                        summary_task = spawn_selected_summary(&client, state, &summary_tx);
                    }
                    KeyCode::Up | KeyCode::Char('k') if state.move_selection(-1) => {
                        stream_task.abort();
                        summary_task.abort();
                        state.begin_stream();
                        stream_task = spawn_selected_stream(&client, state, &tx);
                        summary_task = spawn_selected_summary(&client, state, &summary_tx);
                    }
                    KeyCode::Char('a') if state.cycle_account() => {
                        if let Some(task) = account_task.take() {
                            task.handle.abort();
                        }
                        account_task = spawn_account_refresh(&client, state);
                    }
                    _ => {}
                }
            }
            event = rx.recv() => {
                let Some(event) = event else { break };
                apply_stream_event(state, event);
            }
            _ = account_tick.tick(), if account_task.is_none() => {
                account_task = spawn_account_refresh(&client, state);
            }
            result = wait_for_account_refresh(&mut account_task), if account_task.is_some() => {
                account_task = None;
                match result {
                    Ok(event) => {
                        state.apply_account_refresh(event.epoch, &event.account_id, event.result);
                    }
                    Err(error) => state.set_account_error(format!("account refresh task failed: {error}")),
                }
            }
            event = summary_rx.recv() => {
                let Some(event) = event else { break };
                apply_summary_event(state, event);
            }
            result = &mut stream_task => {
                let detail = match result {
                    Ok(()) => "market stream stopped unexpectedly".to_owned(),
                    Err(error) => format!("market stream task failed: {error}"),
                };
                return Err(Error::Config(detail));
            }
            result = &mut summary_task => {
                let detail = match result {
                    Ok(()) => "market summary task stopped unexpectedly".to_owned(),
                    Err(error) => format!("market summary task failed: {error}"),
                };
                return Err(Error::Config(detail));
            }
            _ = &mut ctrl_c => break,
            _ = &mut terminate => break,
        }
    }
    stream_task.abort();
    summary_task.abort();
    if let Some(task) = account_task {
        task.handle.abort();
    }
    Ok(())
}

#[cfg(unix)]
async fn termination_signal() {
    use tokio::signal::unix::{SignalKind, signal};

    let Ok(mut terminate) = signal(SignalKind::terminate()) else {
        std::future::pending::<()>().await;
        return;
    };
    let _ = terminate.recv().await;
}

#[cfg(not(unix))]
async fn termination_signal() {
    std::future::pending::<()>().await;
}

#[derive(Debug)]
struct AccountRefreshEvent {
    epoch: u64,
    account_id: WireBigInt,
    result: Result<Account, String>,
}

#[derive(Debug)]
struct AccountRefreshTask {
    handle: JoinHandle<AccountRefreshEvent>,
}

#[derive(Debug)]
struct SummaryRefreshEvent {
    epoch: u64,
    result: Result<MarketSummary, String>,
}

async fn initialize_account_state(client: &NativeClient, state: &mut AppState) {
    let Some(wallet_address) = state.wallet_address.clone() else {
        return;
    };
    let account_caps = match client.owned_mainnet_usdc_accounts(&wallet_address).await {
        Ok(account_caps) => account_caps,
        Err(error) => {
            state.set_account_error(format!("account lookup: {error}"));
            return;
        }
    };
    state.set_account_caps(account_caps);
    if state.account_caps.is_empty() {
        state.set_account_error("no mainnet USDC accounts found");
        return;
    }
    let Some((epoch, account_id)) = state.begin_account_refresh() else {
        return;
    };
    let result = fetch_account(client, &account_id).await;
    state.apply_account_refresh(epoch, &account_id, result);
}

fn spawn_account_refresh(
    client: &NativeClient,
    state: &mut AppState,
) -> Option<AccountRefreshTask> {
    let (epoch, account_id) = state.begin_account_refresh()?;
    let client = client.clone();
    let handle = tokio::spawn(async move {
        let result = fetch_account(&client, &account_id).await;
        AccountRefreshEvent {
            epoch,
            account_id,
            result,
        }
    });
    Some(AccountRefreshTask { handle })
}

async fn wait_for_account_refresh(
    task: &mut Option<AccountRefreshTask>,
) -> Result<AccountRefreshEvent, tokio::task::JoinError> {
    let task = task.as_mut().expect("account task branch is guarded");
    (&mut task.handle).await
}

async fn fetch_account(client: &NativeClient, account_id: &WireBigInt) -> Result<Account, String> {
    let accounts = client
        .account_positions(std::slice::from_ref(account_id))
        .await
        .map_err(|error| format!("account refresh: {error}"))?;
    accounts
        .into_iter()
        .find(|account| account.account_id == *account_id)
        .ok_or_else(|| format!("account {} was omitted from response", account_id.digits()))
}

fn spawn_selected_stream(
    client: &NativeClient,
    state: &AppState,
    tx: &mpsc::UnboundedSender<StreamEvent>,
) -> JoinHandle<()> {
    let client = client.clone();
    let market_id = state
        .selected_market_id()
        .expect("market list is checked before entering the TUI")
        .to_owned();
    let tx = tx.clone();
    let epoch = state.stream_epoch();
    tokio::spawn(async move { stream_market(client, market_id, epoch, tx).await })
}

fn spawn_selected_summary(
    client: &NativeClient,
    state: &AppState,
    tx: &mpsc::UnboundedSender<SummaryRefreshEvent>,
) -> JoinHandle<()> {
    let client = client.clone();
    let market_id = state
        .selected_market_id()
        .expect("market list is checked before entering the TUI")
        .to_owned();
    let epoch = state.stream_epoch();
    let tx = tx.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval_at(
            tokio::time::Instant::now() + Duration::from_secs(10),
            Duration::from_secs(10),
        );
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let result = client
                .market_summary(&market_id)
                .await
                .map_err(|error| format!("market summary refresh: {error}"));
            if tx.send(SummaryRefreshEvent { epoch, result }).is_err() {
                return;
            }
        }
    })
}

fn apply_summary_event(state: &mut AppState, event: SummaryRefreshEvent) {
    if event.epoch != state.stream_epoch() {
        return;
    }
    match event.result {
        Ok(summary) => {
            state.apply_market_summary(&summary.market_id, summary.price, summary.stats);
        }
        Err(error) => state.last_error = Some(error),
    }
}

fn apply_stream_event(state: &mut AppState, event: StreamEvent) {
    if event.epoch != state.stream_epoch() {
        return;
    }
    match event.kind {
        StreamEventKind::Status(status) => state.status = status,
        StreamEventKind::Snapshot(snapshot)
            if Some(snapshot.market_id.as_str()) == state.selected_market_id() =>
        {
            state.replace_snapshot(*snapshot);
        }
        StreamEventKind::Market(market) => {
            if let Some(entry) = state
                .markets
                .iter_mut()
                .find(|entry| entry.market.object_id == market.object_id)
            {
                entry.market = *market;
            }
        }
        StreamEventKind::Oracle(update) => state.apply_oracle(update),
        StreamEventKind::Candle(update) => state.apply_candle(update),
        StreamEventKind::Orderbook(update) => {
            state.apply_orderbook(update);
        }
        StreamEventKind::Error(error) => state.last_error = Some(error),
        StreamEventKind::Snapshot(_) => {}
    }
}

fn is_exit_key(key: &KeyEvent) -> bool {
    matches!(key.code, KeyCode::Char('q') | KeyCode::Esc)
        || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use crate::{
        bigint::WireBigInt,
        market::{MarketPrice, MarketStats, MarketsResponse, OracleUpdate},
        orderbook::OrderBook,
        state::{ConnectionStatus, MarketSnapshot},
    };

    use super::*;

    fn snapshot(market_id: &str, price: f64) -> MarketSnapshot {
        MarketSnapshot {
            market_id: market_id.to_owned(),
            price: MarketPrice {
                market_id: market_id.to_owned(),
                base_price: price,
                collateral_price: 1.0,
                mid_price: Some(price),
                mark_price: price,
            },
            stats: Some(MarketStats {
                volume_usd: 0.0,
                volume_base_asset_amount: 0.0,
                price_change: 0.0,
                price_change_percentage: 0.0,
                base_price: price,
                collateral_price: 1.0,
                mid_price: Some(price),
                mark_price: price,
            }),
            orderbook: OrderBook {
                asks: Vec::new(),
                bids: Vec::new(),
                asks_total_size: 0.0,
                bids_total_size: 0.0,
                best_bid_price: None,
                best_ask_price: None,
                mid_price: None,
                nonce: WireBigInt::from_str("1n").unwrap(),
            },
            candles: Vec::new(),
        }
    }

    #[test]
    fn control_c_is_an_exit_key_in_raw_mode() {
        assert!(is_exit_key(&KeyEvent::new(
            KeyCode::Char('c'),
            KeyModifiers::CONTROL,
        )));
        assert!(!is_exit_key(&KeyEvent::new(
            KeyCode::Char('c'),
            KeyModifiers::NONE,
        )));
    }

    #[test]
    fn stale_epoch_rejects_status_error_and_data() {
        let markets: MarketsResponse =
            serde_json::from_str(include_str!("../tests/fixtures/markets.json")).unwrap();
        let market_id = markets.market_datas[0].market.object_id.clone();
        let mut state = AppState::new(markets.market_datas);
        let old_epoch = state.begin_stream();
        let current_epoch = state.begin_stream();

        apply_stream_event(
            &mut state,
            StreamEvent {
                epoch: current_epoch,
                kind: StreamEventKind::Snapshot(Box::new(snapshot(&market_id, 100.0))),
            },
        );
        apply_stream_event(
            &mut state,
            StreamEvent {
                epoch: current_epoch,
                kind: StreamEventKind::Status(ConnectionStatus::Connected),
            },
        );
        for kind in [
            StreamEventKind::Status(ConnectionStatus::Reconnecting { attempt: 9 }),
            StreamEventKind::Error("stale error".to_owned()),
            StreamEventKind::Oracle(OracleUpdate {
                market_id: market_id.clone(),
                base_price: 999.0,
                collateral_price: 1.0,
            }),
        ] {
            apply_stream_event(
                &mut state,
                StreamEvent {
                    epoch: old_epoch,
                    kind,
                },
            );
        }

        assert_eq!(state.status, ConnectionStatus::Connected);
        assert_eq!(state.last_error, None);
        assert_eq!(state.snapshot.as_ref().unwrap().price.base_price, 100.0);
    }
}
