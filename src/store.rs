//! Persistence: the `(sub, mcp) → encrypted credential set` mapping, and who is
//! signed in.
//!
//! Credentials are encrypted (see [`crate::crypto`]) before they touch a row.
//! Losing the database costs users re-entering their credentials, nothing
//! more.
//!
//! A session's or a login flow's row is believed only if the id presented for it
//! was signed over what the row says, so writing to the database is not enough
//! to act as somebody. Neither is reading it: a row holds only the id's hash.

use std::collections::HashMap;

use anyhow::{Context, Result};
use base64::Engine;
use sha2::{Digest, Sha256};
use sqlx::postgres::{PgPoolOptions, PgRow};
use sqlx::{PgPool, Row};
use time::OffsetDateTime;

use crate::config::Mcp;
use crate::crypto::{Cipher, Signer, is_bound, row_binding};

/// A resolved dashboard session.
pub struct Session {
    pub sub: String,
    pub login: String,
}

/// What a login sends to the issuer, or proves to it, once the browser is back.
/// Both follow from the id in the browser's cookie, so the database has neither.
pub struct OAuthFlow {
    pub csrf: String,
    pub verifier: String,
}

/// What a row holds of the id in a cookie.
fn stored_id(id: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(Sha256::digest(id.as_bytes()))
}

fn new_id() -> String {
    let mut b = [0u8; 32];
    rand::fill(&mut b);
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

/// When a row written now expires. Whole seconds, because Postgres rounds to
/// microseconds and the expiry has to read back as it was signed.
fn expiry(ttl_secs: i64) -> OffsetDateTime {
    (OffsetDateTime::now_utc() + time::Duration::seconds(ttl_secs)).truncate_to_second()
}

/// An expiry as it is signed, to the smallest difference a row can hold.
fn signed_expiry(at: OffsetDateTime) -> String {
    at.unix_timestamp_nanos().to_string()
}

#[derive(Clone)]
pub struct Store {
    pool: PgPool,
    cipher: Cipher,
    signer: Signer,
}

/// What we know about a stored token without decrypting it — enough for the
/// dashboard to show "a token is set, updated X" without exposing the secret.
pub struct TokenMeta {
    pub updated_at: OffsetDateTime,
}

/// What of a user's values for an MCP is saved.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Saving {
    Credentials,
    /// One value beside them, which leaves [`TokenMeta::updated_at`] alone.
    Setting,
}

/// A user's values for one MCP, keyed by [`crate::config::CredentialField::id`].
/// Ordered so the encrypted blob is stable across saves of the same values.
pub type CredentialSet = std::collections::BTreeMap<String, String>;

/// Serialise a credential set for encryption.
fn encode_secret(values: &CredentialSet) -> String {
    serde_json::to_string(values).unwrap_or_else(|_| "{}".to_string())
}

/// Parse a decrypted blob back into a credential set.
fn decode_secret(plain: &str) -> Result<CredentialSet> {
    // Not the parser's error: it can quote the secret.
    serde_json::from_str(plain)
        .ok()
        .context("stored credential is not a set of fields")
}

impl Store {
    pub async fn connect(database_url: &str, cipher: Cipher, signer: Signer) -> Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(8)
            // Fail fast in an outage rather than holding every request.
            .acquire_timeout(std::time::Duration::from_secs(5))
            .connect(database_url)
            .await?;
        Ok(Self {
            pool,
            cipher,
            signer,
        })
    }

    /// Run embedded migrations (idempotent).
    pub async fn migrate(&self) -> Result<()> {
        sqlx::migrate!("./migrations").run(&self.pool).await?;
        Ok(())
    }

    /// Fetch and decrypt a user's credential set for one MCP.
    pub async fn get_credentials(&self, sub: &str, mcp_id: &str) -> Result<Option<CredentialSet>> {
        Ok(self
            .get_credentials_with_meta(sub, mcp_id)
            .await?
            .map(|(values, _)| values))
    }

    /// [`Self::get_credentials`] along with when they were last saved.
    pub async fn get_credentials_with_meta(
        &self,
        sub: &str,
        mcp_id: &str,
    ) -> Result<Option<(CredentialSet, TokenMeta)>> {
        let row = sqlx::query(
            "SELECT enc_secret, updated_at FROM credentials WHERE sub = $1 AND mcp_id = $2",
        )
        .bind(sub)
        .bind(mcp_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let meta = TokenMeta {
            updated_at: row.get("updated_at"),
        };
        Ok(self
            .unseal(sub, mcp_id, row.get("enc_secret"))?
            .map(|values| (values, meta)))
    }

    /// Every credential set a user has stored, keyed by MCP id, for the MCPs
    /// still in the registry.
    pub async fn credentials_for(
        &self,
        sub: &str,
        mcps: &[Mcp],
    ) -> Result<HashMap<String, (CredentialSet, TokenMeta)>> {
        let rows =
            sqlx::query("SELECT mcp_id, enc_secret, updated_at FROM credentials WHERE sub = $1")
                .bind(sub)
                .fetch_all(&self.pool)
                .await?;
        let mut stored = HashMap::with_capacity(rows.len());
        for row in rows {
            let mcp_id: String = row.get("mcp_id");
            if !mcps.iter().any(|m| m.id == mcp_id) {
                continue;
            }
            let Some(values) = self.unseal(sub, &mcp_id, row.get("enc_secret"))? else {
                continue;
            };
            let meta = TokenMeta {
                updated_at: row.get("updated_at"),
            };
            stored.insert(mcp_id, (values, meta));
        }
        Ok(stored)
    }

    /// Replace a user's credential set for an MCP with `merge(stored)`, and
    /// return what was stored before alongside what is stored now.
    ///
    /// The row is locked from read to write, since every change rewrites the
    /// whole encrypted set and two concurrent saves would otherwise lose one
    /// side's fields. `merge` refusing leaves the row untouched and hands its
    /// error back.
    pub async fn update_credentials<E>(
        &self,
        sub: &str,
        mcp_id: &str,
        saving: Saving,
        merge: impl FnOnce(Option<&CredentialSet>) -> std::result::Result<CredentialSet, E>,
    ) -> Result<std::result::Result<(Option<CredentialSet>, CredentialSet), E>> {
        let mut tx = self.pool.begin().await?;
        let stored = sqlx::query(
            "SELECT enc_secret FROM credentials WHERE sub = $1 AND mcp_id = $2 FOR UPDATE",
        )
        .bind(sub)
        .bind(mcp_id)
        .fetch_optional(&mut *tx)
        .await?
        .map(|row| self.unseal(sub, mcp_id, row.get("enc_secret")))
        .transpose()?
        .flatten();

        let values = match merge(stored.as_ref()) {
            Ok(values) => values,
            Err(e) => {
                tx.rollback().await?;
                return Ok(Err(e));
            }
        };
        let sealed = self
            .cipher
            .seal(&encode_secret(&values), &row_binding(sub, mcp_id))?;
        sqlx::query(
            "INSERT INTO credentials (sub, mcp_id, enc_secret, updated_at)
             VALUES ($1, $2, $3, now())
             ON CONFLICT (sub, mcp_id) DO UPDATE SET enc_secret = EXCLUDED.enc_secret,
                 updated_at = CASE WHEN $4 THEN now() ELSE credentials.updated_at END",
        )
        .bind(sub)
        .bind(mcp_id)
        .bind(&sealed)
        .bind(saving == Saving::Credentials)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Ok((stored, values)))
    }

    pub async fn delete_credential(&self, sub: &str, mcp_id: &str) -> Result<()> {
        sqlx::query("DELETE FROM credentials WHERE sub = $1 AND mcp_id = $2")
            .bind(sub)
            .bind(mcp_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Open a stored credential. One not bound to its row counts as not set,
    /// so its owner can enter it again rather than meet an error.
    fn unseal(&self, sub: &str, mcp_id: &str, sealed: &str) -> Result<Option<CredentialSet>> {
        if !is_bound(sealed) {
            tracing::warn!(mcp = %mcp_id, "ignoring a stored credential not bound to its row");
            return Ok(None);
        }
        let plain = self.cipher.open(sealed, &row_binding(sub, mcp_id))?;
        decode_secret(&plain).map(Some)
    }

    /// Rewrite every credential stored as a bare secret, from before an MCP
    /// could have several fields, as a set holding its first field. Run before
    /// serving, since nothing else reads that form: a failed write is an error,
    /// so the gateway does not start and turn the row's owner away. A row that
    /// will not open is left as it is and logged.
    pub async fn name_bare_secrets(&self, mcps: &[Mcp]) -> Result<()> {
        let rows = sqlx::query("SELECT sub, mcp_id, enc_secret FROM credentials")
            .fetch_all(&self.pool)
            .await?;
        let (mut named, mut unreadable) = (0, 0);
        for row in rows {
            let (sub, mcp_id, sealed): (String, String, String) =
                (row.get("sub"), row.get("mcp_id"), row.get("enc_secret"));
            let Some(mcp) = mcps.iter().find(|m| m.id == mcp_id) else {
                continue;
            };
            let binding = row_binding(&sub, &mcp_id);
            let Ok(plain) = self.cipher.open(&sealed, &binding) else {
                unreadable += 1;
                continue;
            };
            if decode_secret(&plain).is_ok() {
                continue;
            }
            let field = mcp.fields.first().map_or("token", |f| f.id.as_str());
            let values = CredentialSet::from([(field.to_string(), plain)]);
            let resealed = self.cipher.seal(&encode_secret(&values), &binding)?;
            // Only if the row still holds what was read: a save that landed in
            // between wins.
            let done = sqlx::query(
                "UPDATE credentials SET enc_secret = $4 WHERE sub = $1 AND mcp_id = $2 AND enc_secret = $3",
            )
            .bind(&sub)
            .bind(&mcp_id)
            .bind(&sealed)
            .bind(resealed)
            .execute(&self.pool)
            .await?;
            named += done.rows_affected();
        }
        if named > 0 {
            tracing::info!(named, "stored bare credentials under their field");
        }
        if unreadable > 0 {
            tracing::warn!(unreadable, "stored credentials that will not open");
        }
        Ok(())
    }

    // ---- Dashboard sessions. The cookie carries the id; the table holds only
    // its hash, so reading the table does not yield usable sessions. The id is
    // signed over the row, so writing the table does not either. ----

    pub async fn create_session(&self, sub: &str, login: &str, ttl_secs: i64) -> Result<String> {
        let expires_at = expiry(ttl_secs);
        let row = ["sessions", sub, login, &signed_expiry(expires_at)];
        let id = self.signer.sign(&new_id(), &row);
        sqlx::query("INSERT INTO sessions (id, sub, login, expires_at) VALUES ($1, $2, $3, $4)")
            .bind(stored_id(&id))
            .bind(sub)
            .bind(login)
            .bind(expires_at)
            .execute(&self.pool)
            .await?;
        Ok(id)
    }

    /// The session `id` names, if its row is as the gateway wrote it.
    pub async fn get_session(&self, id: &str) -> Result<Option<Session>> {
        let row = sqlx::query(
            "SELECT sub, login, expires_at FROM sessions WHERE id = $1 AND expires_at > now()",
        )
        .bind(stored_id(id))
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let (sub, login): (String, String) = (row.get("sub"), row.get("login"));
        if !self.signed(id, &["sessions", &sub, &login], &row) {
            return Ok(None);
        }
        Ok(Some(Session { sub, login }))
    }

    /// Whether `id` was signed for `row`, which holds `values` beside its expiry.
    /// The first of them is its table.
    fn signed(&self, id: &str, values: &[&str], row: &PgRow) -> bool {
        // Postgres holds expiries that do not decode, such as `infinity`.
        let signed = row.try_get("expires_at").is_ok_and(|expires_at| {
            let expires_at = signed_expiry(expires_at);
            self.signer.verify(id, &[values, &[&expires_at]].concat())
        });
        if !signed {
            let table = values[0];
            tracing::warn!(table, "refused a row that its id was not signed for");
        }
        signed
    }

    pub async fn delete_session(&self, id: &str) -> Result<()> {
        sqlx::query("DELETE FROM sessions WHERE id = $1")
            .bind(stored_id(id))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Remove sessions and login flows past their expiry; lookups already
    /// ignore them, so this only keeps the tables from growing.
    pub async fn delete_expired(&self) -> Result<()> {
        sqlx::query("DELETE FROM sessions WHERE expires_at <= now()")
            .execute(&self.pool)
            .await?;
        sqlx::query("DELETE FROM oauth_flows WHERE expires_at <= now()")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    // ---- Logins in progress. A row says only that one has begun and has not
    // been finished. ----

    /// Begin a login, and return the id for the browser to hold.
    pub async fn create_oauth_flow(&self, ttl_secs: i64) -> Result<String> {
        let expires_at = expiry(ttl_secs);
        let row = ["oauth_flows", &signed_expiry(expires_at)];
        let id = self.signer.sign(&new_id(), &row);
        // `csrf` and `verifier` are left empty rather than dropped: a version that
        // reads them does not start once a migration it lacks has run.
        sqlx::query("INSERT INTO oauth_flows (id, csrf, expires_at) VALUES ($1, '', $2)")
            .bind(stored_id(&id))
            .bind(expires_at)
            .execute(&self.pool)
            .await?;
        Ok(id)
    }

    /// The secrets of the login that `id` names, whether or not there is one.
    pub fn oauth_flow(&self, id: &str) -> OAuthFlow {
        OAuthFlow {
            csrf: self.signer.secret(id, "state"),
            verifier: self.signer.secret(id, "verifier"),
        }
    }

    /// Finish the login that `id` names: whether it was in progress, which it no
    /// longer is.
    pub async fn take_oauth_flow(&self, id: &str) -> Result<bool> {
        let row = sqlx::query(
            "DELETE FROM oauth_flows WHERE id = $1 AND expires_at > now() RETURNING expires_at",
        )
        .bind(stored_id(id))
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.is_some_and(|row| self.signed(id, &["oauth_flows"], &row)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_sets_round_trip() {
        let values = CredentialSet::from([
            ("username".to_string(), "me@icloud.com".to_string()),
            ("password".to_string(), "abcd-efgh".to_string()),
        ]);
        assert_eq!(decode_secret(&encode_secret(&values)).unwrap(), values);
    }

    #[test]
    fn only_a_set_of_fields_decodes() {
        for raw in [
            "fmu1-abc123",
            "12345",
            "[\"a\"]",
            "\"quoted\"",
            "{\"a\": 1}",
        ] {
            let error = format!("{:#}", decode_secret(raw).unwrap_err());
            assert!(!error.contains(raw), "the error quotes the secret");
        }
    }

    /// The Postgres in `TEST_DATABASE_URL`; `None`, to skip, locally without one.
    async fn database() -> Option<Store> {
        let Ok(url) = std::env::var("TEST_DATABASE_URL") else {
            assert!(std::env::var_os("CI").is_none(), "set TEST_DATABASE_URL");
            eprintln!("skipped: set TEST_DATABASE_URL to a Postgres");
            return None;
        };
        let key = [7u8; 32];
        let (cipher, signer) = (Cipher::new(&key).unwrap(), Signer::new(&key).unwrap());
        let store = Store::connect(&url, cipher, signer).await.unwrap();
        store.migrate().await.unwrap();
        Some(store)
    }

    #[tokio::test]
    async fn a_session_is_refused_once_its_row_is_changed() {
        let Some(store) = database().await else {
            return;
        };
        for change in [
            "sub = 'github:victim'",
            "login = 'victim'",
            "expires_at = expires_at + interval '1 day'",
            "expires_at = expires_at + interval '1 microsecond'",
            "expires_at = 'infinity'",
        ] {
            let id = store.create_session("github:1", "pat", 600).await.unwrap();
            let session = store.get_session(&id).await.unwrap().unwrap();
            assert_eq!((&*session.sub, &*session.login), ("github:1", "pat"));

            let update = format!("UPDATE sessions SET {change} WHERE id = $1");
            let done = sqlx::query(sqlx::AssertSqlSafe(update))
                .bind(stored_id(&id))
                .execute(&store.pool)
                .await
                .unwrap();
            assert_eq!(done.rows_affected(), 1);
            assert!(store.get_session(&id).await.unwrap().is_none(), "{change}");
            store.delete_session(&id).await.unwrap();
        }
    }

    #[tokio::test]
    async fn a_session_row_the_gateway_did_not_write_is_refused() {
        let Some(store) = database().await else {
            return;
        };
        let own = store.create_session("github:1", "pat", 600).await.unwrap();
        let (_, tag) = own.split_once('.').unwrap();
        let chosen = new_id();
        for id in [chosen.clone(), format!("{chosen}.{tag}")] {
            sqlx::query(
                "INSERT INTO sessions (id, sub, login, expires_at)
                 VALUES ($1, 'github:victim', 'victim', now() + interval '10 minutes')",
            )
            .bind(stored_id(&id))
            .execute(&store.pool)
            .await
            .unwrap();
            assert!(store.get_session(&id).await.unwrap().is_none(), "{id}");
            store.delete_session(&id).await.unwrap();
        }
        store.delete_session(&own).await.unwrap();
    }

    #[tokio::test]
    async fn a_login_is_finished_once_and_only_as_it_was_begun() {
        let Some(store) = database().await else {
            return;
        };
        let id = store.create_oauth_flow(600).await.unwrap();
        assert!(store.take_oauth_flow(&id).await.unwrap());
        assert!(!store.take_oauth_flow(&id).await.unwrap());

        for change in [
            "expires_at = expires_at + interval '1 day'",
            "expires_at = 'infinity'",
        ] {
            let id = store.create_oauth_flow(600).await.unwrap();
            let update = format!("UPDATE oauth_flows SET {change} WHERE id = $1");
            let done = sqlx::query(sqlx::AssertSqlSafe(update))
                .bind(stored_id(&id))
                .execute(&store.pool)
                .await
                .unwrap();
            assert_eq!(done.rows_affected(), 1);
            assert!(!store.take_oauth_flow(&id).await.unwrap(), "{change}");
        }

        let chosen = new_id();
        sqlx::query(
            "INSERT INTO oauth_flows (id, csrf, expires_at)
             VALUES ($1, '', now() + interval '10 minutes')",
        )
        .bind(stored_id(&chosen))
        .execute(&store.pool)
        .await
        .unwrap();
        assert!(!store.take_oauth_flow(&chosen).await.unwrap());
    }

    #[tokio::test]
    async fn the_row_of_a_login_gives_nothing_of_it_away() {
        let Some(store) = database().await else {
            return;
        };
        let id = store.create_oauth_flow(600).await.unwrap();
        let flow = store.oauth_flow(&id);
        let row: String =
            sqlx::query_scalar("SELECT to_jsonb(f)::text FROM oauth_flows f WHERE id = $1")
                .bind(stored_id(&id))
                .fetch_one(&store.pool)
                .await
                .unwrap();
        let (random, tag) = id.split_once('.').unwrap();
        for secret in [random, tag, &flow.csrf, &flow.verifier] {
            assert!(!row.contains(secret), "{row}");
        }
        // Presenting what the row does hold is no use either.
        assert!(!store.take_oauth_flow(&stored_id(&id)).await.unwrap());
        assert!(store.take_oauth_flow(&id).await.unwrap());
    }

    #[tokio::test]
    async fn rows_in_older_forms_are_named_or_can_be_entered_again() {
        let Some(store) = database().await else {
            return;
        };
        let cipher = &store.cipher;
        // Ids of its own, so tests sharing the database do not meet.
        let sub = format!("forms-{}", std::process::id());
        let mcps: Vec<Mcp> = serde_json::from_value(serde_json::json!([
            {"id": "forms-bare", "name": "A", "backend": "http://x/mcp",
             "fields": [{"id": "key", "label": "Key", "header": "X-Key"}]},
            {"id": "forms-unbound", "name": "B", "backend": "http://x/mcp",
             "fields": [{"id": "key", "label": "Key", "header": "X-Key"}]},
        ]))
        .unwrap();
        let bare = cipher
            .seal("fmu1-abc123", &row_binding(&sub, "forms-bare"))
            .unwrap();
        for (id, sealed) in [
            ("forms-bare", bare),
            (
                "forms-unbound",
                cipher.seal_unbound("{\"key\":\"planted\"}"),
            ),
        ] {
            sqlx::query("INSERT INTO credentials (sub, mcp_id, enc_secret) VALUES ($1, $2, $3)")
                .bind(&sub)
                .bind(id)
                .bind(sealed)
                .execute(&store.pool)
                .await
                .unwrap();
        }

        // Twice, as two replicas starting would.
        store.name_bare_secrets(&mcps).await.unwrap();
        store.name_bare_secrets(&mcps).await.unwrap();

        let set = |value: &str| CredentialSet::from([("key".to_string(), value.to_string())]);
        assert_eq!(
            store.get_credentials(&sub, "forms-bare").await.unwrap(),
            Some(set("fmu1-abc123"))
        );
        assert_eq!(
            store.get_credentials(&sub, "forms-unbound").await.unwrap(),
            None
        );
        let all = store.credentials_for(&sub, &mcps).await.unwrap();
        assert_eq!(all.keys().collect::<Vec<_>>(), ["forms-bare"]);

        store
            .update_credentials(&sub, "forms-unbound", Saving::Credentials, |stored| {
                assert!(stored.is_none());
                Ok::<_, ()>(set("entered again"))
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            store.get_credentials(&sub, "forms-unbound").await.unwrap(),
            Some(set("entered again"))
        );
        for mcp in &mcps {
            store.delete_credential(&sub, &mcp.id).await.unwrap();
        }
    }

    #[test]
    fn encoding_is_stable_for_the_same_values() {
        let a = CredentialSet::from([
            ("b".to_string(), "2".to_string()),
            ("a".to_string(), "1".to_string()),
        ]);
        let b = CredentialSet::from([
            ("a".to_string(), "1".to_string()),
            ("b".to_string(), "2".to_string()),
        ]);
        assert_eq!(encode_secret(&a), encode_secret(&b));
    }

    #[test]
    fn empty_sets_round_trip_to_empty() {
        assert!(
            decode_secret(&encode_secret(&CredentialSet::new()))
                .unwrap()
                .is_empty()
        );
    }
}
