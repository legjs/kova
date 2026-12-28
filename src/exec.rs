//! Running a command with exactly one account's credentials.
//!
//! CLIs and MCP servers cannot be reached by a credential helper -- they read
//! environment variables. Rather than exporting those into the shell, where
//! every unrelated process inherits them, `exec` injects them into the single
//! process that needs them.

use std::collections::{BTreeMap, BTreeSet};

use crate::config::Account;
use crate::provider::{always_cleared, Value};
use crate::sources::{self, Runner, TokenError};

/// The environment changes to apply before running a command.
#[derive(Debug, Default)]
pub struct EnvPlan {
    /// Variables to set, with their values.
    pub set: BTreeMap<String, String>,
    /// Variables to unset before setting anything.
    pub remove: BTreeSet<String>,
}

/// For a command that must not be handed a credential: clear, set nothing.
/// Clearing still happens, so a token the shell exported cannot reach a tool
/// that would then authenticate as it (R11).
pub fn plan_cleared() -> EnvPlan {
    EnvPlan {
        remove: cleared(),
        set: BTreeMap::new(),
    }
}

/// The account's token and url under every name its provider's tools read.
pub fn plan_env(runner: &dyn Runner, account: &Account) -> Result<EnvPlan, TokenError> {
    // A provider with no variables (GitLab, whose credential is the
    // keychain's) injects nothing and has nothing to ask a CLI for.
    if account.provider.variables().is_empty() {
        return Ok(EnvPlan {
            remove: cleared(),
            set: BTreeMap::new(),
        });
    }
    let token = sources::token(runner, &account.token_owner())?;
    let url = account.url.clone().unwrap_or_default();

    let set = account
        .provider
        .variables()
        .iter()
        .map(|(name, value)| {
            let value = match value {
                Value::Token => token.clone(),
                Value::Url => url.clone(),
            };
            (name.to_string(), value)
        })
        .collect();

    Ok(EnvPlan {
        remove: cleared(),
        set,
    })
}

/// What `kova exec --show` prints, one fact per line.
///
/// Each injected variable is named together with its fingerprint -- the only
/// form a secret takes in output (R10). The value is not printed, not even
/// behind a debug switch: a plan is for deciding whether to run the command,
/// not for reading the credential out of kova. A plan that injects nothing
/// says so in words rather than printing an empty list (R8).
///
/// Pure formatting of a plan already in hand: no IO, no clock (R15).
pub fn describe(account: &Account, reason: &str, plan: &EnvPlan) -> Vec<String> {
    use crate::cli_i18n::{t, tf};

    let mut lines = vec![tf(
        "account {} -- {}",
        "账号 {} —— {}",
        &[&account.name, &reason],
    )];

    if plan.set.is_empty() {
        lines.push(
            t(
                "nothing is injected by this account: its credential is not an \
                 environment variable",
                "这个账号不注入任何变量：它的凭据不在环境变量里",
            )
            .to_string(),
        );
    } else {
        for (name, value) in &plan.set {
            lines.push(tf(
                "inject {} = fingerprint {}",
                "注入 {} = 指纹 {}",
                &[name, &sources::fingerprint(value)],
            ));
        }
    }

    if !plan.remove.is_empty() {
        let names = plan.remove.iter().cloned().collect::<Vec<_>>().join(", ");
        lines.push(tf("clear {}", "清除 {}", &[&names]));
    }

    lines
}

fn cleared() -> BTreeSet<String> {
    always_cleared().into_iter().map(String::from).collect()
}
