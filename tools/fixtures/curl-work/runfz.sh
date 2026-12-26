cd "$(dirname "$0")/fz"; F=/Users/rdirg/Documents/my-project/repost/crates/formats
sed 's/curl-shim/curl-fz/' ../shim/Cargo.toml > Cargo.toml; cp $F/tests/fixtures/curl/{words,browsers,options}.json tests/fixtures/curl/
python3 - "$F" <<'PY'
import sys
s=open(sys.argv[1]+'/src/curl.rs').read()
a=s.index("    #[test]\n    fn commands_give_the_request_that_curl_sends"); 
s=s[:a]+'''    #[test]
    fn fuzz() {
        let mut n = 0;
        for case in cases(COMMANDS) {
            let command = text(&case, "command").unwrap();
            let bad = match (parse(command), text(&case["wire"], "error")) {
                (Err(_), Some(_)) => None,
                (Err(e), None) => Some(format!("we refuse: {e:?}")),
                (Ok(_), Some(e)) => Some(format!("curl refuses: {e}")),
                (Ok(r), None) => check_wire(&r, &case["wire"]).err().map(|e| format!("{e}\\n  {:?} {:?}", r, r.ignored)),
            };
            if let Some(bad) = bad { n += 1; println!("{command}\\n  {bad}"); }
        }
        assert_eq!(n, 0);
    }
}
'''
open('src/curl.rs','w').write(s)
PY
echo 'pub mod curl;' > src/lib.rs
CARGO_TARGET_DIR=/private/tmp/claude-501/s/745233130673/scratchpad/target-curl cargo test -j 3 fuzz 2>&1 | sed -n '/^error/,$p;/^running/,$p'
