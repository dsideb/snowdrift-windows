//! What Task Manager's "Startup apps" page says about a sign-in entry. When
//! the user turns one off there, Windows leaves it in the Run key and notes
//! the choice in a value of the same name under
//! `HKCU\...\Explorer\StartupApproved\Run`: an odd first byte means off.

/// Whether Windows runs an entry with this StartupApproved value (None: the
/// page never touched it).
pub fn approved(value: Option<&[u8]>) -> bool {
    value.and_then(|v| v.first()).is_none_or(|b| b & 1 == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_task_managers_choice() {
        assert!(approved(None));
        assert!(approved(Some(&[])));
        assert!(approved(Some(&[2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])));
        assert!(approved(Some(&[6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])));
        assert!(!approved(Some(&[3, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8])));
        assert!(!approved(Some(&[7, 0, 0, 0])));
    }
}
