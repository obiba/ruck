//! RPackagesService (installed packages, install/update/remove) and DataSHIELDPackagesROperation.
//! Every operation runs on its own server connection (`rserver::execute`).

use rserve::Rexp;
use serde::Serialize;

use crate::models::RPackage;
use crate::rserver::{self, ROpError, eval, raw};

const DEFAULT_FIELDS: [&str; 8] = [
    "Title",
    "Description",
    "Author",
    "Maintainer",
    "Date/Publication",
    "AggregateMethods",
    "AssignMethods",
    "Options",
];

/// `.datashieldFind.R`, from Rock's resources.
const DATASHIELD_FIND: &str = include_str!("datashield-find.R");

/// RServerService.execute of an RScriptROperation.
fn execute(script: &str, serialize: bool) -> Result<Option<Rexp>, ROpError> {
    rserver::execute(|c| eval(c, script, serialize))
}

/// RStringMatrix as Jackson writes it: NA strings are `null`.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RStringMatrix {
    column_names: Vec<Option<String>>,
    row_names: Vec<Option<String>>,
    rows: Vec<Vec<Option<String>>>,
}

impl RStringMatrix {
    /// The constructor fills the names, then the values, and stops (logging) at the first
    /// part that is not strings; `getRows` reads the values column-major.
    fn of(matrix: Option<&Rexp>) -> Result<Self, ROpError> {
        let mut m = RStringMatrix::default();
        let mut values: &[Option<String>] = &[];
        if let Some(dims) = matrix.and_then(|r| r.attr("dimnames"))
            && let Some(dimnames) = dims.named_items()
        {
            let names = |i: usize| -> Option<Vec<Option<String>>> {
                let d = dimnames.get(i)?.1;
                if matches!(d.value, rserve::Value::Null) {
                    Some(vec![Some(String::new())])
                } else {
                    d.as_strings().map(<[_]>::to_vec)
                }
            };
            // ponytail: a dimnames list shorter than 2 throws in Java (500); here it stops.
            if let Some(rows) = names(0) {
                m.row_names = rows;
                if let Some(cols) = names(1) {
                    m.column_names = cols;
                    if let Some(v) = matrix.and_then(Rexp::as_strings) {
                        values = v;
                    }
                }
            }
        }
        let (nr, nc) = (m.row_names.len(), m.column_names.len());
        m.rows = (0..nr)
            .map(|r| {
                (0..nc)
                    .map(|c| values.get(r + c * nr).cloned().ok_or(ROpError::Unhandled))
                    .collect()
            })
            .collect::<Result<_, _>>()?;
        Ok(m)
    }
}

fn installed(serialize: bool) -> Result<Option<Rexp>, ROpError> {
    execute(
        &format!(
            "installed.packages(fields=c('{}'))",
            DEFAULT_FIELDS.join("','")
        ),
        serialize,
    )
}

pub fn installed_raw() -> Result<Vec<u8>, ROpError> {
    raw(installed(true)?)
}

pub fn installed_matrix() -> Result<RStringMatrix, ROpError> {
    RStringMatrix::of(installed(false)?.as_ref())
}

pub fn description_raw(name: &str) -> Result<Vec<u8>, ROpError> {
    raw(execute(&format!("packageDescription('{name}')"), true)?)
}

/// A logical result (NA: no such package) is a 404; otherwise each named field with its first
/// value (T10: Rock reads REngine 0.6-8.1's swapped map; this is what it means).
pub fn description(name: &str) -> Result<RPackage, ROpError> {
    let r = execute(&format!("packageDescription('{name}')"), false)?.ok_or(ROpError::Unhandled)?;
    if matches!(r.value, rserve::Value::Bool(_)) {
        return Err(ROpError::NoSuchElement(Some(format!(
            "No package with name: {name}"
        ))));
    }
    let items = r.named_items().ok_or(ROpError::Unhandled)?;
    let mut fields = indexmap::IndexMap::new();
    for (field, value) in items {
        let first = value.as_strings().ok_or(ROpError::Unhandled)?.first();
        if let Some(field) = field {
            fields.insert(
                field.to_string(),
                first.cloned().ok_or(ROpError::Unhandled)?,
            );
        }
    }
    Ok(RPackage {
        name: name.to_string(),
        fields,
    })
}

/// checkAlphanumeric: `[a-zA-Z0-9\-\\.]+` (the backslash is allowed).
fn check_name(name: &str) -> Result<(), ROpError> {
    if !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '\\' | '.'))
    {
        Ok(())
    } else {
        Err(ROpError::IllegalArgument(format!(
            "Not a valid name: {name}"
        )))
    }
}

/// removePackage: any failure is only logged.
pub fn remove(name: &str) {
    if check_name(name).is_ok() {
        let _ = execute(&format!("remove.packages('{name}')"), false);
    }
}

fn repos() -> String {
    crate::state()
        .config
        .r_repos
        .iter()
        .map(|r| crate::java::trim(r))
        .collect::<Vec<_>>()
        .join("','")
}

fn install_command(name: &str) -> String {
    format!("install.packages('{name}', repos=c('{}'))", repos())
}

fn ensure_command(name: &str) -> String {
    format!(
        "if (!require('{name}', character.only=TRUE)) {{ {} }}",
        install_command(name)
    )
}

/// RServerPackagesController.installPackage: `manager` picks CRAN (default, or empty), GitHub
/// or Bioconductor; any other value installs nothing.
pub fn install(name: &str, git_ref: Option<&str>, manager: &str) -> Result<(), ROpError> {
    let is = |m: &str| crate::java::equals_ignore_case(manager, m);
    if manager.is_empty() || is("cran") {
        check_name(name)?;
        execute(&install_command(name), false)?;
    } else if is("gh") || is("github") {
        let git_ref = git_ref.filter(|r| !r.is_empty()).unwrap_or("master");
        execute(&ensure_command("remotes"), false)?;
        let (user, repo) = if name.contains('/') {
            // String.split drops trailing empty strings; a missing part throws (500).
            let mut parts: Vec<&str> = name.split('/').collect();
            while parts.last() == Some(&"") {
                parts.pop();
            }
            let (Some(user), Some(repo)) = (parts.first(), parts.get(1)) else {
                return Err(ROpError::Unhandled);
            };
            check_name(user)?;
            check_name(repo)?;
            (*user, *repo)
        } else {
            check_name(name)?;
            ("obiba", name)
        };
        execute(
            &format!("remotes::install_github('{user}/{repo}', ref='{git_ref}', upgrade=FALSE)"),
            false,
        )?;
    } else if is("bioc") || is("bioconductor") {
        check_name(name)?;
        execute(&ensure_command("BiocManager"), false)?;
        execute(
            &format!("BiocManager::install('{name}', ask = FALSE)"),
            false,
        )?;
    }
    Ok(())
}

/// updateAllPackages: update.packages into the first library path.
pub fn update_all() -> Result<(), ROpError> {
    let paths = execute(".libPaths()", false)?.ok_or(ROpError::Unhandled)?;
    let lib = paths
        .as_strings()
        .ok_or(ROpError::Unhandled)?
        .first()
        .ok_or(ROpError::Unhandled)?
        .clone()
        .unwrap_or_else(|| "null".into());
    execute(
        &format!(
            "update.packages(ask = FALSE, repos = c('{}'), instlib = '{lib}')",
            repos()
        ),
        false,
    )?;
    Ok(())
}

/// DataSHIELDPackagesROperation: writes `.datashieldFind.R` to the R working directory,
/// sources it, then serializes or JSON-encodes `.datashieldFind()`.
fn datashield(serialize: bool) -> Result<Option<Rexp>, ROpError> {
    rserver::execute(|c| {
        c.write_file(".datashieldFind.R", DATASHIELD_FIND.as_bytes())
            .map_err(|e| ROpError::Runtime(e.to_string()))?;
        // The one-argument eval: serialized, as Rock runs it.
        eval(c, "base::source('.datashieldFind.R')", true)?;
        if serialize {
            eval(c, ".datashieldFind()", true)
        } else {
            eval(
                c,
                "jsonlite::toJSON(.datashieldFind(), auto_unbox = F)",
                false,
            )
        }
    })
}

pub fn datashield_raw() -> Result<Vec<u8>, ROpError> {
    raw(datashield(true)?)
}

/// REXP.asString of the JSON: `None` for NA.
pub fn datashield_json() -> Result<Option<String>, ROpError> {
    let r = datashield(false)?.ok_or(ROpError::Unhandled)?;
    let first = r.as_strings().ok_or(ROpError::Unhandled)?.first();
    Ok(first.ok_or(ROpError::Unhandled)?.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_as_rock_checks_them() {
        for ok in ["dsBase", "data.table", "a-b", "a\\", "R6"] {
            assert!(check_name(ok).is_ok(), "{ok}");
        }
        for bad in ["", "a'b", "a b", "a/b", "a,b", "é", "a_b"] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn matrix_as_rock_reads_it() {
        use rserve::Value::{Str, Vector};
        let s = |v: &[&str]| Rexp {
            value: Str(v.iter().map(|x| Some(x.to_string())).collect()),
            attrs: vec![],
        };
        let m = Rexp {
            value: Str(["a", "b", "c", "d", "e", "f"]
                .map(|x| Some(x.into()))
                .into()),
            attrs: vec![(
                "dimnames".into(),
                Rexp {
                    value: Vector(vec![s(&["r1", "r2"]), s(&["c1", "c2", "c3"])]),
                    attrs: vec![],
                },
            )],
        };
        assert_eq!(
            serde_json::to_string(&RStringMatrix::of(Some(&m)).unwrap()).unwrap(),
            r#"{"columnNames":["c1","c2","c3"],"rowNames":["r1","r2"],"rows":[["a","c","e"],["b","d","f"]]}"#
        );
        assert_eq!(
            serde_json::to_string(&RStringMatrix::of(None).unwrap()).unwrap(),
            r#"{"columnNames":[],"rowNames":[],"rows":[]}"#
        );
    }
}
