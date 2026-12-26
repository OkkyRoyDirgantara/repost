//! Which attributes of an authorization are secret (data model section 5). The one table for
//! everybody who encrypts, hides or lists them.

/// The secret attributes of each type of authorization. Also has the ones that only some versions
/// of Postman write, such as `code_verifier`.
pub const SECRET_ATTRIBUTES: &[(&str, &[&str])] = &[
    ("basic", &["password"]),
    ("digest", &["password"]),
    ("ntlm", &["password"]),
    ("bearer", &["token"]),
    ("apikey", &["value"]),
    ("jwt", &["secret", "privateKey"]),
    (
        "oauth2",
        &[
            "accessToken",
            "refreshToken",
            "idToken",
            "clientSecret",
            "password",
            "code",
            "codeVerifier",
            "code_verifier",
        ],
    ),
    (
        "oauth1",
        &["consumerSecret", "tokenSecret", "privateKey", "verifier"],
    ),
    ("awsv4", &["secretKey", "sessionToken"]),
    ("hawk", &["authKey"]),
    ("edgegrid", &["accessToken", "clientToken", "clientSecret"]),
    ("asap", &["privateKey"]),
];

/// Lists of parameters in `oauth2`. Every `value` in them is secret.
pub const SECRET_LISTS: &[&str] = &[
    "authRequestParams",
    "tokenRequestParams",
    "refreshRequestParams",
];

/// Whether an attribute is secret by its meaning, such as `password` of `basic`.
pub fn is_secret_attribute(auth_type: &str, key: &str) -> bool {
    SECRET_ATTRIBUTES
        .iter()
        .any(|(name, keys)| *name == auth_type && keys.contains(&key))
}

/// Whether an attribute is a list of parameters whose values are all secret.
pub fn is_secret_list(auth_type: &str, key: &str) -> bool {
    auth_type == "oauth2" && SECRET_LISTS.contains(&key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_knows_an_attribute_only_for_its_own_type() {
        for (auth_type, key) in [
            ("basic", "password"),
            ("oauth2", "refreshToken"),
            ("oauth2", "idToken"),
            ("oauth2", "code"),
            ("oauth2", "codeVerifier"),
            ("oauth2", "code_verifier"),
            ("oauth1", "verifier"),
        ] {
            assert!(is_secret_attribute(auth_type, key), "{auth_type} {key}");
        }
        for (auth_type, key) in [
            ("basic", "username"),
            ("bearer", "password"),
            ("oauth2", "clientId"),
            ("oauth1", "code"),
            ("unknown", "password"),
        ] {
            assert!(!is_secret_attribute(auth_type, key), "{auth_type} {key}");
        }
        assert!(is_secret_list("oauth2", "tokenRequestParams"));
        assert!(!is_secret_list("oauth1", "tokenRequestParams"));
        assert!(!is_secret_attribute("oauth2", "tokenRequestParams"));
    }
}
