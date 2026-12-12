use super::*;
use crate::secret::bound_for_test;

#[test]
fn response_body_refuses_secrets_across_chunks() {
    let secrets = [bound_for_test("TOKEN", b"reflected-authentication")];
    let mut client = Vec::new();
    let mut writer = BodyWriter::new(&mut client, &secrets);
    writer
        .write_all(b"permitted data before reflected-")
        .unwrap();
    let failure = writer.write_all(b"authentication");
    assert_eq!(
        writer
            .finish(
                failure
                    .map(|_| BodyCopyOutcome::Complete)
                    .map_err(|_| EgressDenyReason::UpstreamProtocolError)
            )
            .err(),
        Some(EgressDenyReason::UpstreamCredentialRejected),
    );
    assert_eq!(client, b"permitted");
}
