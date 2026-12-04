//! Paths that are one file where case or Unicode form is ignored (decision #1827): `status` and `audit --collisions`.

use anyhow::Result;
use pyn_proto as api;

use crate::client::Api;
use crate::{json_out, sanitize, table};

/// A row per spelling; rows with one GROUP and NAME are the same path.
fn table_of(groups: &[api::CollisionGroup]) -> String {
    let mut rows = Vec::new();
    for (group, g) in groups.iter().enumerate() {
        for (name, spellings) in g.names.iter().enumerate() {
            let kind = if spellings.len() > 1 {
                "same path"
            } else {
                "separate name"
            };
            for path in spellings {
                rows.push(vec![
                    (group + 1).to_string(),
                    (name + 1).to_string(),
                    kind.to_string(),
                    sanitize::text(path).into_owned(),
                ]);
            }
        }
    }
    table::render(&["GROUP", "NAME", "KIND", "PATH"], &rows)
}

/// Prints nothing without a group.
pub fn print(groups: &[api::CollisionGroup]) {
    if groups.is_empty() {
        return;
    }
    println!("paths that are one file where case or Unicode form is ignored:");
    println!("{}", table_of(groups));
}

pub fn report(api: &Api) -> Result<()> {
    let req = api.on_branch(api.get(&api.repo_route("/collisions")?));
    let groups = api.all_pages(&req, "after", |p: api::CollisionPage| {
        (p.groups, p.next_after)
    })?;
    if json_out::on() {
        json_out::print_as("collisions", &groups);
    } else if groups.is_empty() {
        println!("no colliding paths");
    } else {
        print(&groups);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_spelling_is_a_row_with_its_group_name_and_kind() {
        let own = |s: &[&str]| s.iter().map(|p| p.to_string()).collect();
        let group = api::CollisionGroup {
            key: "a.png".into(),
            names: vec![own(&["A.PNG", "A.png"]), own(&["a.png"])],
        };
        assert_eq!(
            table_of(&[group]),
            "GROUP  NAME  KIND           PATH\n\
             1      1     same path      A.PNG\n\
             1      1     same path      A.png\n\
             1      2     separate name  a.png"
        );
    }
}
