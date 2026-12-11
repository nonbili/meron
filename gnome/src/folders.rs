//! An account's own folders, as `folders.list` gives them, laid out for the
//! folder switcher: a tree, as in Meron, flattened into indented rows.

use serde_json::Value;

/// One row of the switcher: a folder of the account, or a step of a path
/// no folder stands at ("[Gmail]" over "[Gmail]/Sent Mail"), shown but not
/// picked. A folder the server says can't be opened (`\Noselect`) is such
/// a step too.
#[derive(Debug, PartialEq)]
pub struct TreeRow {
    pub depth: usize,
    /// The folder's own name, without the path it sits under.
    pub leaf: String,
    pub folder: Option<Value>,
}

struct Node {
    leaf: String,
    folder: Option<Value>,
    children: Vec<Node>,
}

/// The folders as a tree, in the order the core lists them. Only a folder's
/// own delimiter splits its name: without one, the server shows no hierarchy
/// and a "/" is part of the name.
pub fn tree(folders: &[Value]) -> Vec<TreeRow> {
    let mut roots: Vec<Node> = Vec::new();
    for folder in folders {
        let shown = text(folder, "display_name");
        let shown = if shown.is_empty() {
            text(folder, "name")
        } else {
            shown
        };
        let delimiter = text(folder, "delimiter");
        let segments: Vec<&str> = if delimiter.is_empty() {
            vec![shown.as_str()]
        } else {
            shown
                .split(delimiter.as_str())
                .filter(|s| !s.is_empty())
                .collect()
        };
        let Some((last, parents)) = segments.split_last() else {
            continue;
        };
        let mut level = &mut roots;
        for segment in parents {
            let at = match level.iter().position(|node| node.leaf == *segment) {
                Some(at) => at,
                None => {
                    level.push(Node {
                        leaf: segment.to_string(),
                        folder: None,
                        children: Vec::new(),
                    });
                    level.len() - 1
                }
            };
            level = &mut level[at].children;
        }
        let opens = text(folder, "special_use") != "noselect";
        // A path step seen earlier as a parent turns out to be a folder too.
        match level
            .iter_mut()
            .find(|node| node.leaf == *last && node.folder.is_none())
        {
            Some(node) => {
                if opens {
                    node.folder = Some(folder.clone());
                }
            }
            None => level.push(Node {
                leaf: last.to_string(),
                folder: opens.then(|| folder.clone()),
                children: Vec::new(),
            }),
        }
    }
    let mut rows = Vec::new();
    flatten(roots, 0, &mut rows);
    rows
}

fn flatten(nodes: Vec<Node>, depth: usize, rows: &mut Vec<TreeRow>) {
    for node in nodes {
        rows.push(TreeRow {
            depth,
            leaf: node.leaf,
            folder: node.folder,
        });
        flatten(node.children, depth + 1, rows);
    }
}

/// Which rows a filter leaves: the folders whose path holds `needle`, and
/// the rows they sit under, so a match keeps its place in the tree. Each row
/// is its depth, its path, and whether it is a folder (headings never match
/// by themselves). An empty filter leaves every row.
pub fn filtered(rows: &[(usize, &str, bool)], needle: &str) -> Vec<bool> {
    let needle = needle.trim().to_lowercase();
    if needle.is_empty() {
        return vec![true; rows.len()];
    }
    let mut shown = vec![false; rows.len()];
    // The rows over the current one, by depth.
    let mut over: Vec<usize> = Vec::new();
    for (index, (depth, path, folder)) in rows.iter().enumerate() {
        over.truncate(*depth);
        if *folder && path.to_lowercase().contains(&needle) {
            shown[index] = true;
            for parent in &over {
                shown[*parent] = true;
            }
        }
        over.push(index);
    }
    shown
}

/// The account's folder for a role, as the core finds it for the unified
/// view: the Inbox always, otherwise the first folder holding the role.
pub fn for_role(folders: &[Value], role: &str) -> Option<String> {
    if role == "inbox" {
        return Some("INBOX".to_string());
    }
    folders
        .iter()
        .find(|folder| text(folder, "role") == role)
        .map(|folder| text(folder, "name"))
}

fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn folder(name: &str, delimiter: Option<&str>, role: &str) -> Value {
        json!({ "name": name, "display_name": name, "delimiter": delimiter, "role": role })
    }

    fn rows(folders: &[Value]) -> Vec<(usize, String, bool)> {
        tree(folders)
            .into_iter()
            .map(|row| (row.depth, row.leaf, row.folder.is_some()))
            .collect()
    }

    #[test]
    fn nests_by_each_folders_delimiter() {
        let folders = [
            folder("INBOX", Some("/"), "inbox"),
            folder("Work", Some("/"), "folder"),
            folder("Work-old", Some("/"), "folder"),
            folder("Work/Clients", Some("/"), "folder"),
        ];
        assert_eq!(
            rows(&folders),
            [
                (0, "INBOX".into(), true),
                (0, "Work".into(), true),
                (1, "Clients".into(), true),
                (0, "Work-old".into(), true),
            ]
        );
    }

    #[test]
    fn a_path_without_its_own_folder_is_a_heading() {
        let folders = [
            folder("[Gmail]/Sent Mail", Some("/"), "sent"),
            folder("[Gmail]/Trash", Some("/"), "trash"),
        ];
        assert_eq!(
            rows(&folders),
            [
                (0, "[Gmail]".into(), false),
                (1, "Sent Mail".into(), true),
                (1, "Trash".into(), true),
            ]
        );
    }

    #[test]
    fn a_parent_listed_after_its_child_is_still_a_folder() {
        let folders = [
            folder("Work.Clients", Some("."), "folder"),
            folder("Work", Some("."), "folder"),
        ];
        assert_eq!(
            rows(&folders),
            [(0, "Work".into(), true), (1, "Clients".into(), true)]
        );
    }

    #[test]
    fn without_a_delimiter_a_slash_is_part_of_the_name() {
        let folders = [folder("Q1/Q2 plans", None, "folder")];
        assert_eq!(rows(&folders), [(0, "Q1/Q2 plans".into(), true)]);
    }

    #[test]
    fn shows_the_decoded_name() {
        let mut work = folder("&MMQw,TDz-", Some("/"), "folder");
        work["display_name"] = json!("メール");
        assert_eq!(tree(&[work])[0].leaf, "メール");
    }

    #[test]
    fn a_folder_that_cant_be_opened_is_a_heading() {
        let mut gmail = folder("[Gmail]", Some("/"), "folder");
        gmail["special_use"] = json!("noselect");
        let folders = [gmail, folder("[Gmail]/Sent Mail", Some("/"), "sent")];
        assert_eq!(
            rows(&folders),
            [(0, "[Gmail]".into(), false), (1, "Sent Mail".into(), true)]
        );
        // Listed after its child, it stays a heading.
        let mut parent = folder("Lists", Some("/"), "folder");
        parent["special_use"] = json!("noselect");
        let folders = [folder("Lists/Rust", Some("/"), "folder"), parent];
        assert_eq!(
            rows(&folders),
            [(0, "Lists".into(), false), (1, "Rust".into(), true)]
        );
    }

    #[test]
    fn a_filter_keeps_the_rows_over_a_match() {
        let rows = [
            (0, "Work", true),
            (1, "Work/Clients", true),
            (0, "[Gmail]", false),
            (1, "[Gmail]/Clients", true),
            (1, "[Gmail]/Sent Mail", true),
            (0, "Receipts", true),
        ];
        assert_eq!(
            filtered(&rows, "clients"),
            [true, true, true, true, false, false]
        );
        // A heading never matches by itself.
        assert_eq!(
            filtered(&rows, "gmail"),
            [false, false, true, true, true, false]
        );
        assert_eq!(filtered(&rows, "  "), [true; 6]);
    }

    #[test]
    fn finds_the_folder_for_a_role() {
        let folders = [
            folder("INBOX", Some("/"), "inbox"),
            folder("[Gmail]/Sent Mail", Some("/"), "sent"),
        ];
        assert_eq!(for_role(&folders, "inbox").as_deref(), Some("INBOX"));
        assert_eq!(
            for_role(&folders, "sent").as_deref(),
            Some("[Gmail]/Sent Mail")
        );
        assert_eq!(for_role(&folders, "archive"), None);
        assert_eq!(for_role(&[], "inbox").as_deref(), Some("INBOX"));
    }
}
