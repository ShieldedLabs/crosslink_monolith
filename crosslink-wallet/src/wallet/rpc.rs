//! The standalone wallet's JSON-RPC server: the `wallet_*` methods zebrad used to serve for its
//! in-process wallet, with the same names, parameters, results and error codes, so a script only
//! changes the port. Optionally also the faucet's `requestfaucetdonation`.
//!
//! JSON-RPC 1.0/2.0 over HTTP POST, positional (array) params as zebrad took them; a single
//! object param may also be passed bare.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::header::ORIGIN;
use hyper::{Method, Request, Response, StatusCode};
use serde_json::{json, Value};
use zcash_primitives::transaction::StakingActionRequest;

use crate::wallet::{WalletRpcState, WalletState};

/// zcashd's RPC_VERIFY_ERROR, which zebrad used for every failed wallet action.
const VERIFY_ERROR: i64 = -25;
/// zcashd's RPC_IN_WARMUP.
const IN_WARMUP: i64 = -28;
const INVALID_PARAMS: i64 = -32602;
const METHOD_NOT_FOUND: i64 = -32601;
const PARSE_ERROR: i64 = -32700;
/// A body larger than this is refused unread.
const MAX_REQUEST_BYTES: usize = 1 << 20;

#[derive(Clone)]
pub struct RpcContext {
    pub rpc: Arc<WalletRpcState>,
    pub wallet_state: Arc<Mutex<WalletState>>,
    /// Serve `requestfaucetdonation` from this wallet's faucet.
    pub faucet: bool,
}

struct RpcError {
    code: i64,
    message: String,
}
fn err(code: i64, message: impl Into<String>) -> RpcError { RpcError { code, message: message.into() } }

/// Binds `listen` and serves until the process ends. Returns the bound address once listening.
pub async fn serve(listen: SocketAddr, ctx: RpcContext) -> Result<SocketAddr, String> {
    if !listen.ip().to_canonical().is_loopback() {
        tracing::warn!(
            name: "wallet.rpc_not_loopback",
            %listen,
            "the wallet's JSON-RPC address is not a loopback address: every host that can reach it can spend from this wallet. \
             Set rpc.listen (or --rpc-listen) to an address such as {}",
            super::config::DEFAULT_RPC_LISTEN,
        );
    }
    let listener = tokio::net::TcpListener::bind(listen).await.map_err(|e| format!("wallet JSON-RPC cannot listen on {listen}: {e}"))?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else { continue };
            let ctx = ctx.clone();
            tokio::spawn(async move {
                let service = hyper::service::service_fn(move |req| handle_http(ctx.clone(), req));
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    Ok(bound)
}

async fn handle_http(ctx: RpcContext, req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let reply = |status: StatusCode, body: Value| {
        Ok(Response::builder()
            .status(status)
            .header("Content-Type", "application/json")
            .body(Full::new(Bytes::from(body.to_string())))
            .unwrap())
    };
    // A browser names the page that sent a POST in its Origin header; scripts send none. No web page
    // has business here, so the header is refused whatever it names, before the body is read.
    if req.headers().contains_key(ORIGIN) {
        return reply(StatusCode::FORBIDDEN, json!({"error": "the wallet's JSON-RPC does not serve web pages: send the request without an Origin header"}));
    }
    if req.method() != Method::POST {
        return reply(StatusCode::METHOD_NOT_ALLOWED, json!({"error": "POST a JSON-RPC request"}));
    }
    let body = match http_body_util::Limited::new(req.into_body(), MAX_REQUEST_BYTES).collect().await {
        Ok(b) => b.to_bytes(),
        Err(_) => return reply(StatusCode::PAYLOAD_TOO_LARGE, json!({"error": "request too large"})),
    };
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return reply(StatusCode::OK, error_response(Value::Null, None, err(PARSE_ERROR, "Parse error")));
    };
    if let Value::Array(batch) = request {
        let mut out = Vec::with_capacity(batch.len());
        for one in batch {
            out.push(handle_one(&ctx, one).await);
        }
        return reply(StatusCode::OK, Value::Array(out));
    }
    reply(StatusCode::OK, handle_one(&ctx, request).await)
}

fn error_response(id: Value, version: Option<&Value>, e: RpcError) -> Value {
    let mut r = json!({"id": id, "error": {"code": e.code, "message": e.message}});
    match version {
        Some(v) => { r["jsonrpc"] = v.clone(); }
        None => { r["result"] = Value::Null; }
    }
    r
}

async fn handle_one(ctx: &RpcContext, request: Value) -> Value {
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let version = request.get("jsonrpc").cloned();
    let method = request.get("method").and_then(Value::as_str).unwrap_or("").to_string();
    let params = match request.get("params").cloned().unwrap_or(Value::Array(vec![])) {
        Value::Array(a) => a,
        Value::Null => vec![],
        one => vec![one],
    };
    match call(ctx, &method, params).await {
        Ok(result) => {
            let mut r = json!({"id": id, "result": result});
            match &version {
                Some(v) => { r["jsonrpc"] = v.clone(); }
                None => { r["error"] = Value::Null; }
            }
            r
        }
        Err(e) => error_response(id, version.as_ref(), e),
    }
}

fn param<T: serde::de::DeserializeOwned>(params: &[Value], i: usize, name: &str) -> Result<T, RpcError> {
    let v = params.get(i).ok_or_else(|| err(INVALID_PARAMS, format!("missing parameter {name}")))?;
    serde_json::from_value(v.clone()).map_err(|e| err(INVALID_PARAMS, format!("invalid parameter {name}: {e}")))
}

/// How long a caller waits for the wallet to build and submit what it asked for.
const ACTION_TIMEOUT: Duration = Duration::from_secs(600);

async fn wait_reply<T>(rx: tokio::sync::oneshot::Receiver<Result<T, String>>) -> Result<T, String> {
    match tokio::time::timeout(ACTION_TIMEOUT, rx).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err("the wallet dropped the request".to_string()),
        Err(_) => Err("the wallet did not finish in time".to_string()),
    }
}

async fn call(ctx: &RpcContext, method: &str, params: Vec<Value>) -> Result<Value, RpcError> {
    match method {
        "get_wallet_ufvk" => Ok(json!(*ctx.rpc.ufvk.lock().unwrap())),

        "wallet_staking_action" => {
            let request: StakingActionRequest = param(&params, 0, "staking_action")?;
            let (tx, rx) = tokio::sync::oneshot::channel();
            // The request is not echoed back: one variant carries a finalizer key seed.
            let fail = |e: String| err(VERIFY_ERROR, format!("Staking action failed: {e}"));
            if ctx.rpc.stage_staking(request, tx).is_err() {
                return Err(fail("Another stake in progress, please try again soon".into()));
            }
            let reply = wait_reply(rx).await.map_err(fail)?;
            Ok(serde_json::to_value(reply).expect("WalletStakingActionReply serializes"))
        }

        // The bond key an offline signer signs a conversion for (crosslink-cold-signer convert), and
        // the salt that gives it back to wallet_staking_action's ConvertFinalizerRewardSigned.
        "wallet_prepare_conversion" => {
            let finalizer: String = param(&params, 0, "finalizer")?;
            let amount_zats: u64 = param(&params, 1, "amount_zats")?;
            let fail = |e: String| err(VERIFY_ERROR, format!("Preparing the conversion failed: {e}"));
            let (tx, rx) = tokio::sync::oneshot::channel();
            if ctx.rpc.stage_prepare_conversion(finalizer, amount_zats, tx).is_err() {
                return Err(fail("Another conversion is being prepared, please try again soon".into()));
            }
            let (bond_key, bond_salt) = wait_reply(rx).await.map_err(fail)?;
            Ok(json!({ "bond_key": bond_key, "bond_salt": bond_salt }))
        }

        "wallet_staking_positions" => {
            let (active, unbonding, withdrawable) = ctx.rpc.staking_positions.lock().unwrap().clone();
            // Present each (bond, latest value) pair as one flat JSON object, as zebrad did.
            let position = |(bond, latest_zats): &(_, u64)| {
                let mut val = serde_json::to_value(bond).expect("ScanBond serializes to an object");
                val.as_object_mut().unwrap().insert("latest_val".to_string(), (*latest_zats).into());
                val
            };
            let active_json: serde_json::Map<String, Value> = active
                .iter()
                .map(|(finalizer, positions)| (finalizer.to_string(), positions.iter().map(position).collect()))
                .collect();
            // zebrad read these from its state; the wallet knows the current roster's.
            let (roster, chain, burned) = { let ws = ctx.wallet_state.lock().unwrap(); (ws.roster.clone(), ws.chain, ws.stake_positions_burned.clone()) };
            let finalizer_addresses: serde_json::Map<String, Value> = active
                .keys()
                .map(|finalizer| {
                    let address = roster
                        .iter()
                        .find(|m| m.pub_key == *finalizer)
                        .and_then(|m| m.finalizer_address.zip(chain))
                        .map(|(a, chain)| Value::String(super::finalizer_address_text(&a, chain.network)))
                        .unwrap_or(Value::Null);
                    (finalizer.to_string(), address)
                })
                .collect();
            Ok(json!({
                "active": active_json,
                "finalizer_addresses": finalizer_addresses,
                "unbonding": unbonding.into_iter().map(|(bond, latest_zats, from_h)| {
                    let mut val = position(&(bond, latest_zats));
                    val.as_object_mut().unwrap().insert("withdrawable_from".to_string(), from_h.into());
                    val
                }).collect::<Vec<_>>(),
                // By the staking calendar alone: the node also wants the unbonding final, and
                // does not tell the wallet what is final.
                "withdrawable": withdrawable.iter().map(position).collect::<Vec<_>>(),
                // A bond whose create the wallet has not seen has no value to show.
                "burned": burned.iter().filter(|(bond, latest_zats)| *latest_zats != u64::MAX && bond.initial_val != u64::MAX).map(position).collect::<Vec<_>>(),
            }))
        }

        "wallet_spendable_funds" => match ctx.rpc.spendable_funds.lock().unwrap().clone() {
            Some(funds) => Ok(serde_json::to_value(funds).expect("WalletSpendableFunds serializes")),
            None => Err(err(IN_WARMUP, "Wallet has not finished its first sync pass")),
        },

        "wallet_basic_send" => {
            let value_zats: u64 = param(&params, 0, "value_zats")?;
            let dst_address: String = param(&params, 1, "dst_address")?;
            let fail = |e: String| err(VERIFY_ERROR, format!("Send of {value_zats} zats to \"{dst_address}\" failed: {e}"));
            let (tx, rx) = tokio::sync::oneshot::channel();
            if ctx.rpc.stage_basic_send(value_zats, dst_address.clone(), tx).is_err() {
                return Err(fail("Another send in progress, please try again soon".into()));
            }
            let reply = wait_reply(rx).await.map_err(fail)?;
            Ok(serde_json::to_value(reply).expect("WalletSendReply serializes"))
        }

        "wallet_merge_notes" => {
            let fail = |e: String| err(VERIFY_ERROR, format!("Merge notes failed: {e}"));
            let (tx, rx) = tokio::sync::oneshot::channel();
            if ctx.rpc.stage_merge_notes(tx).is_err() {
                return Err(fail("Another merge in progress, please try again soon".into()));
            }
            Ok(Value::String(wait_reply(rx).await.map_err(fail)?))
        }

        "requestfaucetdonation" if ctx.faucet => {
            let address = match params.first() {
                Some(Value::String(s)) => s.clone(),
                Some(v) => v.get("address").and_then(Value::as_str).map(str::to_string)
                    .ok_or_else(|| err(INVALID_PARAMS, "expected {\"address\": \"<unified address>\"}"))?,
                None => return Err(err(INVALID_PARAMS, "missing parameter address")),
            };
            match crate::wallet::faucet_request(address.clone()) {
                Ok(amount) => Ok(json!({ "amount": amount })),
                Err(e) => Err(err(VERIFY_ERROR, format!("Faucet request for \"{address}\" failed: {e}"))),
            }
        }

        _ => Err(err(METHOD_NOT_FOUND, format!("Method not found: {method}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn post(addr: SocketAddr, body: &str) -> Value {
        let res = reqwest::Client::new()
            .post(format!("http://{addr}"))
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        serde_json::from_str(&res.text().await.unwrap()).unwrap()
    }

    fn context() -> RpcContext {
        RpcContext { rpc: WalletRpcState::new(), wallet_state: Arc::new(Mutex::new(WalletState::default())), faucet: false }
    }

    /// The status and body a request for the viewing key is answered with, sent with `origin`.
    async fn ask_with_origin(origin: Option<&str>) -> (StatusCode, String) {
        let ctx = context();
        ctx.rpc.publish_ufvk("uviewtest1x".into());
        let addr = serve("127.0.0.1:0".parse().unwrap(), ctx).await.unwrap();
        let mut request = reqwest::Client::new()
            .post(format!("http://{addr}"))
            .body(r#"{"id":1,"method":"get_wallet_ufvk"}"#);
        if let Some(origin) = origin { request = request.header("Origin", origin); }
        let response = request.send().await.unwrap();
        (response.status(), response.text().await.unwrap())
    }

    /// A request with an Origin header is refused, whatever the header names: a page elsewhere,
    /// one served from this host, or the `null` of a sandboxed page.
    #[tokio::test]
    async fn a_request_with_an_origin_is_refused() {
        for origin in ["https://example.com", "http://127.0.0.1:18237", "null"] {
            let (status, body) = ask_with_origin(Some(origin)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{origin}: {body}");
            assert!(body.contains("Origin header") && !body.contains("uviewtest1x"), "{origin}: {body}");
        }
    }

    #[tokio::test]
    async fn a_request_with_an_origin_is_refused_control() {
        let (status, body) = ask_with_origin(None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(body.contains("uviewtest1x"), "{body}");
    }

    /// Keeps the names of the events logged while it is the default subscriber.
    #[derive(Clone, Default)]
    struct EventNames(Arc<Mutex<Vec<&'static str>>>);

    impl tracing::Subscriber for EventNames {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool { true }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id { tracing::span::Id::from_u64(1) }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) { self.0.lock().unwrap().push(event.metadata().name()); }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    async fn warns_when_listening_on(listen: &str) -> bool {
        let names = EventNames::default();
        let _guard = tracing::subscriber::set_default(names.clone());
        let _ = serve(listen.parse().unwrap(), context()).await;
        let names = names.0.lock().unwrap();
        names.contains(&"wallet.rpc_not_loopback")
    }

    /// 192.0.2.1 is a documentation address no host has, so the test opens no port to others.
    #[tokio::test]
    async fn an_address_off_loopback_is_warned_about() {
        assert!(warns_when_listening_on("192.0.2.1:0").await);
    }

    #[tokio::test]
    async fn an_address_off_loopback_is_warned_about_control() {
        for listen in ["127.0.0.1:0", "[::1]:0", "[::ffff:127.0.0.1]:0"] {
            assert!(!warns_when_listening_on(listen).await, "{listen}");
        }
    }

    #[tokio::test]
    async fn serves_wallet_methods() {
        let rpc = WalletRpcState::new();
        let ctx = RpcContext { rpc: rpc.clone(), wallet_state: Arc::new(Mutex::new(WalletState::default())), faucet: false };
        let addr = serve("127.0.0.1:0".parse().unwrap(), ctx).await.unwrap();

        let r = post(addr, r#"{"jsonrpc":"2.0","id":1,"method":"wallet_spendable_funds","params":[]}"#).await;
        assert_eq!(r["error"]["code"], -28, "{r}");
        assert_eq!(r["jsonrpc"], "2.0");

        let r = post(addr, r#"{"id":"a","method":"get_wallet_ufvk","params":[]}"#).await;
        assert_eq!(r["result"], Value::Null, "{r}");
        rpc.publish_ufvk("uviewtest1x".into());
        let r = post(addr, r#"{"id":2,"method":"get_wallet_ufvk"}"#).await;
        assert_eq!(r["result"], "uviewtest1x");

        let r = post(addr, r#"{"id":3,"method":"requestfaucetdonation","params":[{"address":"x"}]}"#).await;
        assert_eq!(r["error"]["code"], -32601, "faucet is off: {r}");

        // A send waits in its slot until the engine answers it; a second is refused meanwhile.
        let first = tokio::spawn(post(addr, r#"{"id":4,"method":"wallet_basic_send","params":[5000,"utest1abc"]}"#));
        while rpc.basic_send.lock().unwrap().is_none() { tokio::task::yield_now().await; }
        let r = post(addr, r#"{"id":5,"method":"wallet_basic_send","params":[1,"utest1abc"]}"#).await;
        assert_eq!(r["error"]["message"], "Send of 1 zats to \"utest1abc\" failed: Another send in progress, please try again soon");
        let (value, address, tx) = rpc.basic_send.lock().unwrap().take().unwrap();
        assert_eq!((value, address.as_str()), (5000, "utest1abc"));
        tx.send(Err("Insufficient funds".into())).unwrap();
        let r = first.await.unwrap();
        assert_eq!(r["error"]["code"], -25);
        assert_eq!(r["error"]["message"], "Send of 5000 zats to \"utest1abc\" failed: Insufficient funds");

        let r = post(addr, r#"{"id":6,"method":"wallet_staking_action","params":[{"bogus":1}]}"#).await;
        assert_eq!(r["error"]["code"], -32602, "{r}");
    }
}
