//! Which recursive operation needs how much stack at a given depth?
//! Usage: stack_use OP DEPTH STACK_KB. Aborts when the stack is too small.
use json_tree::*;
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (op, depth, kb) = (
        args[1].clone(),
        args[2].parse::<usize>().unwrap(),
        args[3].parse::<usize>().unwrap(),
    );
    let text = "{\"a\":[".repeat(depth / 2) + &"]}".repeat(depth / 2);
    let tree = parse_with(
        &text,
        ParseOptions {
            max_depth: depth,
            ..Default::default()
        },
    )
    .unwrap();
    let other = std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn({
            let text = text.clone();
            move || {
                parse_with(
                    &text,
                    ParseOptions {
                        max_depth: depth,
                        ..Default::default()
                    },
                )
                .unwrap()
            }
        })
        .unwrap()
        .join()
        .unwrap();
    std::thread::Builder::new()
        .stack_size(kb * 1024)
        .spawn(move || match op.as_str() {
            "drop" => {
                drop(tree);
                std::mem::forget(other);
            }
            "clone" => {
                let c = tree.clone();
                std::mem::forget((c, tree, other));
            }
            "eq" => {
                assert!(tree == other);
                std::mem::forget((tree, other));
            }
            "debug" => {
                let s = format!("{tree:?}");
                assert!(!s.is_empty());
                std::mem::forget((tree, other));
            }
            "write" => {
                let s = to_string(&tree);
                assert!(!s.is_empty());
                std::mem::forget((tree, other));
            }
            _ => panic!("unknown"),
        })
        .unwrap()
        .join()
        .unwrap();
}
