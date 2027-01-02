//! `agent-workspace-server server-update …`: how the host's updater says and
//! asks things. Only someone who can run commands on the host as the app's
//! own user gets here, which is who could replace the app anyway. Each call
//! is one short transaction and prints one line of JSON.

use std::{collections::BTreeMap, time::Duration};

use anyhow::{Context, bail};
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use super::{Ending, Measured, Offer};
use crate::config::AppConfig;

/// The largest file read: an offer names at most a few hundred changes.
const MOST_BYTES: u64 = 1024 * 1024;

pub async fn run(
    config: &AppConfig,
    pool: &PgPool,
    arguments: &[String],
) -> anyhow::Result<String> {
    let Some((verb, options)) = arguments.split_first() else {
        bail!("server-update needs facts, offer, next, step, switch or end");
    };
    let options = Options::parse(options)?;
    if verb == "facts" {
        options.only(&[])?;
        let plan = crate::preflight::migration_plan(pool).await?;
        return Ok(json!({
            "commit": crate::health::BUILD_COMMIT,
            "pending": plan.pending.len(),
            "unknown": plan.unknown.len(),
            "changed": plan.changed.len(),
        })
        .to_string());
    }
    let mut transaction = crate::db::scoped_tx(pool).await?;
    let said = match verb.as_str() {
        "offer" => {
            options.only(&["file"])?;
            let offer: Offer = read(options.get("file")?)?;
            hex(&offer.commit, 40, "commit")?;
            hex(&offer.from_commit, 40, "fromCommit")?;
            hex(&offer.digest, 64, "digest")?;
            for change in &offer.changes {
                hex(&change.commit, 40, "a change's commit")?;
                if change.title.trim().is_empty() {
                    bail!("a change needs a title");
                }
            }
            checks(&offer.measured)?;
            super::offer(&mut transaction, config, &offer).await
        }
        "next" => {
            options.only(&["safe-ones-go", "running"])?;
            let running = options.get("running")?;
            hex(running, 40, "--running")?;
            super::next(&mut transaction, options.flag("safe-ones-go")?, running).await
        }
        "step" => {
            options.only(&["id", "step"])?;
            super::step(&mut transaction, options.id()?, options.get("step")?).await?;
            transaction.commit().await?;
            return Ok(json!({ "act": "go" }).to_string());
        }
        "switch" => {
            options.only(&["id", "file", "safe-ones-go", "backup-seconds"])?;
            let measured: Measured = read(options.get("file")?)?;
            checks(&measured)?;
            let backup = options
                .0
                .get("backup-seconds")
                .map(|seconds| seconds.parse::<u64>())
                .transpose()
                .context("--backup-seconds is a number")?
                .map(Duration::from_secs);
            super::switch(
                &mut transaction,
                config,
                options.id()?,
                &measured,
                options.flag("safe-ones-go")?,
                backup,
            )
            .await
        }
        "end" => {
            options.only(&["id", "outcome", "detail"])?;
            let outcome = Ending::parse(options.get("outcome")?)
                .context("--outcome is live, went_back, stopped or stuck")?;
            super::end(
                &mut transaction,
                config,
                options.id()?,
                outcome,
                options.get("detail")?,
            )
            .await
        }
        _ => bail!("server-update takes facts, offer, next, step, switch or end"),
    }
    .with_context(|| format!("server-update {verb}"))?;
    transaction.commit().await?;
    Ok(serde_json::to_string(&said)?)
}

struct Options(BTreeMap<String, String>);

impl Options {
    fn parse(arguments: &[String]) -> anyhow::Result<Self> {
        let mut options = BTreeMap::new();
        for pair in arguments.chunks(2) {
            let [name, value] = pair else {
                bail!("expected --name value arguments");
            };
            let Some(name) = name.strip_prefix("--") else {
                bail!("expected --name value arguments");
            };
            if options.insert(name.to_owned(), value.clone()).is_some() {
                bail!("--{name} is given twice");
            }
        }
        Ok(Self(options))
    }

    fn only(&self, allowed: &[&str]) -> anyhow::Result<()> {
        match self.0.keys().find(|name| !allowed.contains(&name.as_str())) {
            Some(name) => bail!("unknown option --{name}"),
            None => Ok(()),
        }
    }

    fn get(&self, name: &str) -> anyhow::Result<&str> {
        self.0
            .get(name)
            .map(String::as_str)
            .with_context(|| format!("missing --{name}"))
    }

    fn id(&self) -> anyhow::Result<Uuid> {
        Uuid::parse_str(self.get("id")?).context("--id is an update's id")
    }

    fn flag(&self, name: &str) -> anyhow::Result<bool> {
        self.get(name)?
            .parse()
            .with_context(|| format!("--{name} is true or false"))
    }
}

fn read<T: serde::de::DeserializeOwned>(path: &str) -> anyhow::Result<T> {
    let length = std::fs::metadata(path).context("read --file")?.len();
    if length > MOST_BYTES {
        bail!("--file is too large");
    }
    serde_json::from_slice(&std::fs::read(path).context("read --file")?)
        .context("--file isn't what this command reads")
}

fn hex(value: &str, length: usize, what: &str) -> anyhow::Result<()> {
    let right = value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if !right {
        bail!("{what} is {length} characters, 0 to 9 and a to f");
    }
    Ok(())
}

fn checks(measured: &Measured) -> anyhow::Result<()> {
    if !["green", "failed", "unknown"].contains(&measured.checks.as_str()) {
        bail!("checks is green, failed or unknown");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commit_is_written_out_in_full() {
        assert!(hex(&"a1".repeat(20), 40, "commit").is_ok());
        assert!(hex("a1b2c3d", 40, "commit").is_err());
        assert!(hex(&"A1".repeat(20), 40, "commit").is_err());
        assert!(hex(&"g1".repeat(20), 40, "commit").is_err());
    }

    #[test]
    fn options_come_in_pairs_once_each_and_known() {
        let given = |words: &[&str]| {
            Options::parse(
                &words
                    .iter()
                    .map(|word| (*word).to_owned())
                    .collect::<Vec<_>>(),
            )
        };
        let options = given(&["--safe-ones-go", "true"]).expect("a pair");
        assert!(options.flag("safe-ones-go").expect("a flag"));
        assert!(options.only(&["running"]).is_err());
        assert!(options.only(&["safe-ones-go"]).is_ok());
        assert!(given(&["--running"]).is_err());
        assert!(given(&["running", "x"]).is_err());
        assert!(given(&["--a", "1", "--a", "2"]).is_err());
    }
}
