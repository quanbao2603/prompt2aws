//! RAM-only AWS SSO pending device sessions and cached role credentials with injected [`ClockPort`].

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use p2a_ports::{
    port_error_codes, ClockPort, EphemeralAwsCredentials, PortError, PortErrorCategory,
    SecretString,
};

use crate::OsClock;

const MAX_PENDING_DEVICES: usize = 16;
const MAX_ROLE_SESSIONS: usize = 16;

pub(super) struct PendingDevice {
    pub(super) client_id: String,
    pub(super) client_secret: SecretString,
    pub(super) device_code: SecretString,
    pub(super) sso_region: String,
    pub(super) expires_at_epoch_secs: u64,
    pub(super) access_token: Option<SecretString>,
}

pub(super) struct CachedRoleSession {
    pub(super) expires_at_epoch_secs: u64,
    pub(super) creds: EphemeralAwsCredentials,
}

#[derive(Default)]
pub(super) struct SsoState {
    pub(super) pending_devices: BTreeMap<String, PendingDevice>,
    pub(super) role_sessions: BTreeMap<String, CachedRoleSession>,
}

pub(super) struct SsoSessionStore {
    clock: Arc<dyn ClockPort>,
    state: RwLock<SsoState>,
}

impl std::fmt::Debug for SsoSessionStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SsoSessionStore").finish()
    }
}

impl SsoSessionStore {
    pub(super) fn with_clock(clock: Option<Arc<dyn ClockPort>>) -> Self {
        Self {
            clock: clock.unwrap_or_else(|| Arc::new(OsClock::new())),
            state: RwLock::new(SsoState::default()),
        }
    }

    pub(super) fn now_secs(&self) -> u64 {
        self.clock.now_unix_secs()
    }

    fn prune_state(state: &mut SsoState, now: u64) {
        state
            .pending_devices
            .retain(|_, d| d.expires_at_epoch_secs > now);
        state
            .role_sessions
            .retain(|_, s| s.expires_at_epoch_secs > now);
    }

    pub(super) fn insert_pending(&self, session_id: String, pending: PendingDevice) {
        let now = self.now_secs();
        let mut st = self.state.write().unwrap_or_else(|p| p.into_inner());
        Self::prune_state(&mut st, now);
        if st.pending_devices.len() >= MAX_PENDING_DEVICES {
            if let Some(oldest) = st
                .pending_devices
                .iter()
                .min_by_key(|(_, v)| v.expires_at_epoch_secs)
                .map(|(k, _)| k.clone())
            {
                st.pending_devices.remove(&oldest);
            }
        }
        st.pending_devices.insert(session_id, pending);
    }

    pub(super) fn pending_poll_inputs(
        &self,
        device_session_id: &str,
    ) -> Result<(String, SecretString, SecretString, String), PortError> {
        let now = self.now_secs();
        let mut st = self.state.write().unwrap_or_else(|p| p.into_inner());
        Self::prune_state(&mut st, now);
        let dev = st.pending_devices.get(device_session_id).ok_or_else(|| {
            PortError::invalid_input("AWS SSO device session is missing or expired")
        })?;
        Ok((
            dev.client_id.clone(),
            dev.client_secret.clone(),
            dev.device_code.clone(),
            dev.sso_region.clone(),
        ))
    }

    pub(super) fn set_access_token(&self, device_session_id: &str, token: SecretString) {
        let mut st = self.state.write().unwrap_or_else(|p| p.into_inner());
        if let Some(dev) = st.pending_devices.get_mut(device_session_id) {
            dev.access_token = Some(token);
        }
    }

    pub(super) fn remove_pending(&self, device_session_id: &str) {
        self.state
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .pending_devices
            .remove(device_session_id);
    }

    pub(super) fn bearer_for_device(
        &self,
        device_session_id: &str,
    ) -> Result<(String, SecretString), PortError> {
        let now = self.now_secs();
        let mut st = self.state.write().unwrap_or_else(|p| p.into_inner());
        Self::prune_state(&mut st, now);
        let dev = st.pending_devices.get(device_session_id).ok_or_else(|| {
            PortError::invalid_input("AWS SSO device session is missing or expired")
        })?;
        let token = dev.access_token.clone().ok_or_else(|| {
            PortError::invalid_input("AWS SSO device session has not been authorized yet")
        })?;
        Ok((dev.sso_region.clone(), token))
    }

    pub(super) fn insert_role_session(
        &self,
        aws_session_id: String,
        expires_at_epoch_secs: u64,
        creds: EphemeralAwsCredentials,
    ) {
        let now = self.now_secs();
        let mut st = self.state.write().unwrap_or_else(|p| p.into_inner());
        Self::prune_state(&mut st, now);
        if st.role_sessions.len() >= MAX_ROLE_SESSIONS {
            if let Some(oldest) = st
                .role_sessions
                .iter()
                .min_by_key(|(_, v)| v.expires_at_epoch_secs)
                .map(|(k, _)| k.clone())
            {
                st.role_sessions.remove(&oldest);
            }
        }
        st.role_sessions.insert(
            aws_session_id,
            CachedRoleSession {
                expires_at_epoch_secs,
                creds,
            },
        );
    }

    pub(super) fn resolve_role_session(
        &self,
        aws_session_id: &str,
    ) -> Result<EphemeralAwsCredentials, PortError> {
        let now = self.now_secs();
        let mut st = self.state.write().unwrap_or_else(|p| p.into_inner());
        Self::prune_state(&mut st, now);
        st.role_sessions
            .get(aws_session_id)
            .map(|s| s.creds.clone())
            .ok_or_else(|| {
                PortError::new(
                    port_error_codes::AUTH_FAILED,
                    PortErrorCategory::Auth,
                    "AWS SSO session is missing or expired; sign in again",
                    false,
                )
            })
    }

    pub(super) fn clear_session(&self, session_id: &str) {
        let mut st = self.state.write().unwrap_or_else(|p| p.into_inner());
        st.pending_devices.remove(session_id);
        st.role_sessions.remove(session_id);
    }
}
