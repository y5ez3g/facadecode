//! Login defaults for CLI discovery. Launches and explicit environments bypass this snapshot.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use facade_base::model::error::ErrorBody;
use tokio::sync::watch;
use tokio::time::Instant;

const REFRESH_AFTER: Duration = Duration::from_secs(1);

pub(super) struct LoginContext {
    pub(super) environment: BTreeMap<String, String>,
    pub(super) home: String,
}

type Probe = Result<Arc<LoginContext>, ErrorBody>;

#[derive(Default)]
struct State {
    last_good: Option<Arc<LoginContext>>,
    last_error: Option<ErrorBody>,
    finished_at: Option<Instant>,
    pending: Option<watch::Receiver<Option<Probe>>>,
}

#[derive(Default)]
pub(in crate::control) struct LoginInventory {
    state: Arc<Mutex<State>>,
}

impl LoginInventory {
    /// MCP-9: listings share one login read. A warm lookup starts a refresh after one second
    /// without waiting for it. A known failure is surfaced until a refresh succeeds.
    pub(super) async fn context(
        &self,
        read: impl Future<Output = Result<LoginContext, ErrorBody>> + Send + 'static,
    ) -> Probe {
        let mut pending = {
            let mut state = self.state.lock().expect("login inventory");
            if state.pending.is_none()
                && state
                    .finished_at
                    .is_none_or(|finished| finished.elapsed() >= REFRESH_AFTER)
            {
                let (send, receive) = watch::channel(None);
                state.pending = Some(receive);
                let shared = Arc::clone(&self.state);
                tokio::spawn(async move {
                    let result = read.await.map(Arc::new);
                    let mut state = shared.lock().expect("login inventory");
                    match &result {
                        Ok(context) => {
                            state.last_good = Some(Arc::clone(context));
                            state.last_error = None;
                        }
                        Err(error) => state.last_error = Some(error.clone()),
                    }
                    state.finished_at = Some(Instant::now());
                    state.pending = None;
                    send.send_replace(Some(result));
                });
            }
            match (&state.last_good, &state.last_error, &state.pending) {
                (Some(_), Some(error), _) | (None, Some(error), None) => return Err(error.clone()),
                (Some(context), None, _) => return Ok(Arc::clone(context)),
                (None, _, Some(pending)) => pending.clone(),
                (None, None, None) => unreachable!("the first read is pending or finished"),
            }
        };
        let result = pending
            .wait_for(Option::is_some)
            .await
            .map_err(ErrorBody::internal)?;
        result.as_ref().expect("completed login read").clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use facade_base::model::error::Reason;
    use tokio::sync::oneshot;

    fn login(home: &str) -> LoginContext {
        LoginContext {
            environment: BTreeMap::new(),
            home: home.into(),
        }
    }

    async fn unexpected_probe() -> Result<LoginContext, ErrorBody> {
        panic!("a query started another login probe");
    }

    #[tokio::test(start_paused = true)]
    async fn cold_callers_share_a_login_read() {
        let inventory = LoginInventory::default();
        let (finish, waiting) = oneshot::channel();
        let (first, second, ()) = tokio::join!(
            inventory.context(async move {
                waiting.await.unwrap();
                Ok(login("first"))
            }),
            inventory.context(unexpected_probe()),
            async { finish.send(()).unwrap() },
        );
        assert!(Arc::ptr_eq(&first.unwrap(), &second.unwrap()));
    }

    #[tokio::test(start_paused = true)]
    async fn warm_callers_keep_using_the_snapshot_until_the_refresh_finishes() {
        let inventory = LoginInventory::default();
        let first = inventory
            .context(async { Ok(login("first")) })
            .await
            .unwrap();
        tokio::time::advance(REFRESH_AFTER).await;

        let (finish, waiting) = oneshot::channel();
        let during = inventory
            .context(async move {
                waiting.await.unwrap();
                Ok(login("second"))
            })
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&first, &during));

        let mut refresh = inventory.state.lock().unwrap().pending.clone().unwrap();
        tokio::time::advance(REFRESH_AFTER).await;
        for _ in 0..200 {
            let shared = inventory.context(unexpected_probe()).await.unwrap();
            assert!(Arc::ptr_eq(&first, &shared));
        }
        finish.send(()).unwrap();
        refresh.wait_for(Option::is_some).await.unwrap();
        assert_eq!(
            inventory.context(unexpected_probe()).await.unwrap().home,
            "second"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_refresh_reports_the_login_error_until_a_read_succeeds() {
        let inventory = LoginInventory::default();
        let first = inventory
            .context(async { Ok(login("first")) })
            .await
            .unwrap();
        tokio::time::advance(REFRESH_AFTER).await;

        let failure = ErrorBody::new(Reason::Unavailable, "the login shell exited");
        let login_error = failure.clone();
        let during = inventory.context(async { Err(login_error) }).await.unwrap();
        assert!(Arc::ptr_eq(&first, &during));
        let mut refresh = inventory.state.lock().unwrap().pending.clone().unwrap();
        refresh.wait_for(Option::is_some).await.unwrap();
        assert_eq!(
            inventory.context(unexpected_probe()).await.err(),
            Some(failure.clone())
        );
        assert!(Arc::ptr_eq(
            &first,
            inventory.state.lock().unwrap().last_good.as_ref().unwrap()
        ));

        tokio::time::advance(REFRESH_AFTER).await;
        assert_eq!(
            inventory.context(async { Ok(login("second")) }).await.err(),
            Some(failure)
        );
        let mut refresh = inventory.state.lock().unwrap().pending.clone().unwrap();
        refresh.wait_for(Option::is_some).await.unwrap();
        assert_eq!(
            inventory.context(unexpected_probe()).await.unwrap().home,
            "second"
        );
    }
}
