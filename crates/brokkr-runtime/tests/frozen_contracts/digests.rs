//! Decision 0082 ruling 3: every contract file under `contracts/` is
//! pinned by SHA-256 digest in [`FROZEN`] from the day it lands, and the
//! `contracts/` entries of [`FROZEN`] are held equal to the tree both ways.
//! `fixtures/evaluator/corpus.ndjson` stays pinned alongside them, outside
//! the `contracts/` set comparison, as does `policy/phase-machine.json`.

use std::collections::BTreeSet;

use super::{contracts_tree, digest, workspace};

/// Recorded from this tree before the agent library existed, plus the
/// realms map v1 — pinned when decision 0026 landed `forge.realms/v2`
/// beside it, so "beside, never inside" is machine-checked.
const FROZEN: [(&str, &str); 75] = [
    (
        "contracts/realms.v10.schema.json",
        "e4d88dbc4a9a17d39d1e1556961692586913e500ffbe30e084a4272cb36c7574",
    ),
    (
        "contracts/run-manifest.v17.schema.json",
        "8f7b363afb206c3c0c8d7ba0cef675b2a87193fb0e22dbf85e88d4b5cd36636c",
    ),
    // Decision 0147 ruling 3 adds the optional approval gates beside v15.
    (
        "contracts/run-manifest.v16.schema.json",
        "d40c579d12df68b8e1e2909d02e39ab41967676ede1a168c2ced7330f77cd137",
    ),
    (
        "contracts/effect-boundary.v2.schema.json",
        "70fa7013ad3bc11fe24575ebce0cc3f636fea3629ee96a9840f8720940a9e5c7",
    ),
    // Decision 0109 ruling 8 (#1088 Slice 1; decision 0154) adds
    // `gate-read.v1` as an optional additive payload extension at event_schema 1.
    (
        "contracts/gate-read.v1.schema.json",
        "63847cfc508f6f2a6b021c62347b9d19553856280f8fc2954cde4e8c2c4b71f8",
    ),
    // Decision 0109 Slice 2 extends the gate read provenance beside v1.
    (
        "contracts/gate-read.v2.schema.json",
        "4d57cdd7913485ee0cafff31d55667f2def1c7110d50f2c526bb4fae6adf42c4",
    ),
    // Decision 0006's 2026-10-11 addendum (#434; decision 0140) adds
    // `driver-replay.v1`, `effect-replay.v1`, and `run-manifest.v15` beside v14.
    (
        "contracts/driver-replay.v1.schema.json",
        "503755a4c0bec513ba94c8a6e500b36c5d468225aa3561c69f5e604c270dc705",
    ),
    (
        "contracts/effect-replay.v1.schema.json",
        "a0e16a9235d18f8e9b8d4ab865251ce1601acc56f249bca1c437b11e97d13e08",
    ),
    (
        "contracts/run-manifest.v15.schema.json",
        "32407ac59dfddc91e9127225911382b9de92f68de1b1cd47deea4290b0c8e24e",
    ),
    // Decision 0126 adds v9 beside v8 and pins both.
    (
        "contracts/realms.v8.schema.json",
        "07b4c14fd179b21b62d97468282ac9f9e6948680d104154b84069c70a865ae9b",
    ),
    (
        "contracts/realms.v9.schema.json",
        "18a206b3a15a1c0761c355bf68d6b4576718962cdf1bf351a479d1197e67daff",
    ),
    // Decision 0075 ruling 2 lands seat-record v8 beside v7, frozen here.
    (
        "contracts/seat-record.v7.schema.json",
        "aef8dacddbb10b272dd7008425299467fde452b6ee92302b273b9c7d5b67f80f",
    ),
    // Decision 0109 slice 0109a1 lands seat-record v7 beside v6, which was
    // the new file when decision 0065 slice two landed and is frozen from
    // here.
    (
        "contracts/seat-record.v6.schema.json",
        "aae18b7ff691cd70bd7c47392a2bb5578dfb1aca3622a097c15ef7b11a6a6749",
    ),
    // Decision 0103 (accepted) mints the driver-refusal extension beside
    // the frozen v1 family; its bytes are pinned from here. Fix round
    // 430s4a6 L2 re-pins the unreleased file after the shared route form
    // admits the colon a derived route may carry.
    (
        "contracts/driver-refusal.v1.schema.json",
        "92f02dbd90fa0de181790ba0b5883d0f77f741bc55fcbc1abc72c2421aa49f66",
    ),
    (
        "contracts/effect-refused-after-start.v1.schema.json",
        "731e8a745ba87ff40bc4a6e17c694b73121e38be5f8a57d3ba806431238e96b4",
    ),
    // Decision 0064's 2026-11-03 addendum mints `operator-ending.v1`; its
    // bytes are frozen from here, beside the envelope it rides in.
    (
        "contracts/operator-ending.v1.schema.json",
        "5daf14d01b3b8c86d882d314ce5eb4d67145f7b64504d21ec6351b6286d483e2",
    ),
    (
        "contracts/panel-carry.v1.schema.json",
        "fcea11f339351bea684de3f83a4b658ac6ec3cc31b9b3e2bfd1a6fe185098fce",
    ),
    // Decision 0095 ruling 5 lands `run-manifest.v14` beside v13, which
    // was the new file when #430's capacity slice landed and is frozen
    // from here.
    (
        "contracts/run-manifest.v13.schema.json",
        "e2ec31dab39c459a4f223a65c19a39575de1e1ba8b417cd7cd67e1530beb7d41",
    ),
    // #430's capacity slice lands `run-manifest.v13` beside v12, which was
    // the new file when decision 0065 slice two landed and is frozen from
    // here.
    (
        "contracts/run-manifest.v12.schema.json",
        "23d549c9fc072e5019931f074771c8774b29239abd91d28c3478d368236fc325",
    ),
    // Decision 0065 slice two (SC3) lands `run-manifest.v12` beside v11,
    // which was the new file when slice one landed and is frozen from here.
    (
        "contracts/run-manifest.v11.schema.json",
        "6d03d801f02a5ca587b4111622d3ba7342160694728e2bba8baa5d48acaa33a7",
    ),
    // Decision 0065 slice two (CC3/SC4) lands seat-record v6 beside v5,
    // which was the new file when proposed decision 0056 landed and is
    // frozen from here.
    (
        "contracts/seat-record.v5.schema.json",
        "d0083a17f56f2ba68cf07f028d642a6b900b68c49ccc4e5b1e462e1cce0ff9f1",
    ),
    // Decision 0065 slice two (SC2) lands `forge.realms/v8` beside v7,
    // which was the new file when #487 landed and is frozen from here.
    (
        "contracts/realms.v7.schema.json",
        "ed10a6ba4610668408cc326b593403f22d8abb5310304a5f1f6d74bd6b480d03",
    ),
    // Decision 0075 ruling 5 lands `forge.realms/v7` beside v6,
    // which was the new file when decision 0065 landed and is frozen from
    // here.
    (
        "contracts/realms.v6.schema.json",
        "9a6af611c7fd5fe05dcfedc22fde312ad9919b8c8e77418f7a7d027aaf7586f7",
    ),
    // Proposed decision 0056 ruling 7 lands seat-record v5 beside v4;
    // v4's bytes are pinned here so that slice can prove it edited none
    // of them, exactly as decision 0046 pinned v3's when v4 landed.
    (
        "contracts/seat-record.v4.schema.json",
        "84d1238783db3b77a862207639fafa5c2edaf401c657dca78443e96ab9ae9222",
    ),
    (
        "contracts/realms.v1.schema.json",
        "4a9d0051823995b090935a2a5b326d12ec7953f62c61161b30ec1dbaf0135fbb",
    ),
    // Decision 0046 lands v4, v9, v4 and the boundary extension BESIDE
    // these four; their bytes are pinned here so the slice can prove it
    // edited none of them.
    (
        "contracts/realms.v3.schema.json",
        "52567711de92ccb11d9d7c44731d8abd88913ae390f5f3de6aaeb1d059b962ab",
    ),
    (
        "contracts/run-manifest.v8.schema.json",
        "45560b74755f1c0528ef06679252fb432b1a8cc0b9263e6100f9642f686b1a5d",
    ),
    (
        "contracts/seat-record.v3.schema.json",
        "10528a9efab019f90305dd4e0738f21aeb900442c77effb082139dbf30ca4c73",
    ),
    (
        "contracts/effect-provenance.v1.schema.json",
        "c57d2c997711779495ae7b951e3d07110bd3ccf40f30758cd837729abd43699c",
    ),
    (
        "contracts/event-envelope.v1.schema.json",
        "8863a07c8f5e879afe472b6a2c3060a40e0aa7a46a4132d4302a488d4e9b4f11",
    ),
    (
        "contracts/driver-protocol.v1.schema.json",
        "3435d43bfdc0731dc3895e85871a84301ce96c296dd5e1aa9fb106ca3d257c32",
    ),
    (
        "contracts/run-manifest.v1.schema.json",
        "d612c595e81b17de778a841fc2cea3e1e0769fa9f10204c515d290cfaff6cc96",
    ),
    (
        "contracts/run-manifest.v2.schema.json",
        "771fa0375cd3065c88ccb81775eb80383754bf646877f622e0480adff3ca7588",
    ),
    (
        "contracts/dispatch-envelope.v2.schema.json",
        "14b6bbe0d306f53d29026e4002d14d5b5fae40a12915d67e186a4c3d08f4475b",
    ),
    (
        "fixtures/evaluator/corpus.ndjson",
        "19ed1b05ca04ac0fd3c511b6c6c1c7412a2400b763c27658d964080692cf9964",
    ),
    (
        "contracts/realms.v2.schema.json",
        "23a5da79f07e9f4569350e7f92ba94d514bf088bce116d9f3afc712f0a04c13c",
    ),
    (
        "contracts/run-manifest.v3.schema.json",
        "79e7e87a8d79ae3c6da3f915d44d1940e842a9a150f938886de8917330b65172",
    ),
    (
        "contracts/run-manifest.v4.schema.json",
        "fbb5b01fd79028ad15b2039b5b69b967ad7676d276af7a360d089fd582c2fd5c",
    ),
    (
        "contracts/run-manifest.v5.schema.json",
        "73a6bfa378b2e44c60608d6791e3c21faff96b72b096594c235a588fa3eff4a0",
    ),
    (
        "contracts/run-manifest.v6.schema.json",
        "7f9b5940c334e5596cca724e41a52e26f08fcde478cbefdba244070326bfe3a1",
    ),
    (
        "contracts/run-manifest.v7.schema.json",
        "96e823572a6d0bee51f1b640eb73da7d3c2e9eafaa225f18546a696d26951e0c",
    ),
    (
        "contracts/seat-record.v1.schema.json",
        "91c51d5bea1c5fbc11bab7bbf57b53e6257a85c9424652f9e9162705840e1483",
    ),
    (
        "contracts/seat-record.v2.schema.json",
        "a35c237e1e351a03fb974e9a13a7fc33b9d1a570413626d70367e97a3f501bce",
    ),
    // Decision 0057 lands `forge.realms/v5` beside v4, which was the new
    // file when 0046 landed and is frozen from here: its bytes are pinned
    // so the crossings slice can prove it edited none of them.
    (
        "contracts/realms.v4.schema.json",
        "7f03c61886e91189ae46388eead49a11e52fe70f17fde8d27cf0a33fc08b9ad5",
    ),
    // Decision 0057's recording half lands `run-manifest.v10` beside v9,
    // which was the new file when 0046 landed and is frozen from here.
    (
        "contracts/run-manifest.v9.schema.json",
        "c046add105f94efccba9a4d688016eadc8f2933bdbfe70a9f625991e46878a71",
    ),
    // Decision 0103 ruling 3 mints `forge.host/v2` beside v1; both are pinned
    // from birth, so neither shape moves silently and the loader reads both.
    (
        "contracts/host.v1.schema.json",
        "81eadfe6d066be359f1eb2d38b9a4d5ba94c42b7c6a9929fb31a31af6fa6a2d0",
    ),
    (
        "contracts/host.v2.schema.json",
        "ba8f41b953ba8fe25f6edaf9cd51c8b8a6a5669540cfcef2a74603389b8b316a",
    ),
    // Decision 0105 ruling 2 mints the evidence archive's inventory under
    // decision 0082; its bytes are pinned from birth.
    (
        "contracts/evidence-archive.v1.schema.json",
        "bdb387c0324937c1fffe97c6f50699163fddd083a63d2393102dd25ab800dddf",
    ),
    // Decision 0104 ruling 1(a) mints `forge.host/v3` beside v2, whose bytes
    // did not move: v2 plus one optional shared-local floor on a route.
    (
        "contracts/host.v3.schema.json",
        "efdc12e47030eee6ea9d9d187d1b15581807d1169f8a2b6bb5660b1630ee4cf6",
    ),
    // Decision 0110 ruling 7 mints `forge.host/v4` (a required run ceiling)
    // and decision 0125 ruling 7 `forge.host/v5` (optional ceilings and a
    // demand block), each beside the last and pinned from birth.
    (
        "contracts/host.v4.schema.json",
        "87db9ec8fd5833a07c3e70a79fa60726c50f9060390618e480e072ff915d76d6",
    ),
    (
        "contracts/host.v5.schema.json",
        "63a2028865e4253774fdd843c3428c1ac842b19cfc496106a6686686f19ffeec",
    ),
    // Decision 0138 ruling 2 mints `forge.host/v6` (optional per-realm
    // worktree roots), beside v5 and pinned from birth.
    (
        "contracts/host.v6.schema.json",
        "34690f42c633c41e6a37e5b13a37057820ca0c43736dbb1e7db0116d23b09e36",
    ),
    // Decision 0103 ruling 2(a) mints the provider-wait extension beside
    // the frozen event vocabulary; its bytes are pinned from birth. Fix
    // round 430s4c3 adds `effect/failed.refused`, so the unreleased file
    // is re-pinned in place.
    (
        "contracts/provider-wait.v1.schema.json",
        "7f3b018dd5e50abea8735ecd8c7c8c96684f519e370d9a291c74a77975986dfc",
    ),
    // Decision 0106 ruling 2 mints `provider-wait/v2` beside v1, whose
    // bytes did not move: v2 is v1 plus a held entry's two fields. Fix
    // round 0106b1r10 adds `effect/indeterminate.wait_unwritten`, so the
    // unreleased file is re-pinned in place.
    (
        "contracts/provider-wait.v2.schema.json",
        "083fadf8836c72abbf301eac3d4abaa5ac2a4dd5191b90a0e5fffb4231aa0f50",
    ),
    // Decision 0106 ruling 1 mints `park-cause/v1` as an additive
    // extension at event_schema 1; its bytes are pinned from birth.
    (
        "contracts/park-cause.v1.schema.json",
        "f31f194fef4cbe1973207ee1dc171b8045a671c120b13def89ba14a2734574ec",
    ),
    // Decision 0112 ruling 3 mints `effect-usage/v1` as an additive
    // extension at event_schema 1; its bytes are pinned from birth. Fix
    // round 1193a-r1 re-pins the unreleased file after its `members`
    // description names a sequence's step drivers.
    (
        "contracts/effect-usage.v1.schema.json",
        "a585411f40c8b3546c6cdb6ed5faf3acbbcdabc6b3e5335ec9230d6cd329ea1b",
    ),
    // Decision 0082 ruling 3: every file under `contracts/` is pinned by
    // digest from the day it lands. These 17 schemas (including `realms.v5`
    // and `run-manifest.v10`, folded in from their separate digest pin)
    // complete the set, held equal to `contracts/*.schema.json` below.
    (
        "contracts/dialect.v1.schema.json",
        "72ab5302d68cc8c93631c2bee0286a9b0ff4bdca48ab3193e9cdb2f0dcb4d906",
    ),
    (
        "contracts/dialect.v2.schema.json",
        "febd676bc7505448db4def2b09c3af99d8f100e5e3624eb0c024ccae93ce5074",
    ),
    (
        "contracts/dialect.v3.schema.json",
        "c97a8c5ac4f8acabcff09eae28062308cfbeabad6a84996e8f94caf46974a101",
    ),
    (
        "contracts/effect-boundary.v1.schema.json",
        "61a937666f590f3812f3a697cf88eb9c59bf5d8b83b06f2d748010c15789e90b",
    ),
    (
        "contracts/effect-cleanup.v1.schema.json",
        "066f4100ac247efc207f7230957c0439d6438ac5d8fadac5f23323ba2c25ff08",
    ),
    (
        "contracts/operator-repair.v1.schema.json",
        "b71260077c29a45a583fcf1847f548b199b1f0c528f829a4e679a64a4def8a56",
    ),
    (
        "contracts/operator-settle.v1.schema.json",
        "a7487020d6021ac7163eb494c77f8d51571dd3f993e6d1661441145029c6bc61",
    ),
    (
        "contracts/operator-supersede.v1.schema.json",
        "1ed81263ecfc3d8d0fbc90c8d37268a52b90b24aa6822f7dbf74b519a377270f",
    ),
    (
        "contracts/phase-entered-case.v1.schema.json",
        "8c17d65367b0b649ac048bfd23746e6e1f7d3eb82396318b6be88c0e2d7ef568",
    ),
    (
        "contracts/phase-entered-head.v1.schema.json",
        "e938573de8e343b7a2f2dd9c61454bc20412e43d9014d7b565b91dbd1255c5b9",
    ),
    (
        "contracts/phase-machine.v2.schema.json",
        "d0fbe8efbb217c92e7a604b4d20cdf37bd36b13f3ae90f84fbac253200dab7db",
    ),
    (
        "contracts/realms.v5.schema.json",
        "e0203be78cc2896ce6983d8c8a26417544ccbef311c1b3c63425bfc55a96c1e5",
    ),
    (
        "contracts/run-manifest.v10.schema.json",
        "1093c99ce1ff7bb33c5994f2fa4bba6315f29b911fa9e2b68216f600e2927962",
    ),
    (
        "contracts/run-manifest.v14.schema.json",
        "fcd269632fa259cac4b6fac4f0b1344e44d2cda01015482d36dfaa89cddf72ad",
    ),
    (
        "contracts/seat-record.v8.schema.json",
        "b1627a81c65c71e6bd5299ee2d55165597fd31e40d0493a3ea03676dc56d372f",
    ),
    (
        "contracts/seat-record.v9.schema.json",
        "2138b4e14cc183917a28204fbe8a4fc1b3b4fb33355279b3baae4a0f221fd5ba",
    ),
    (
        "contracts/seat-record.v10.schema.json",
        "e46b221601fbf0eacb317efcff133dd1bb31ba55a62a505c6bb86b448f7f74d6",
    ),
    (
        "contracts/tool-dialect.v1.schema.json",
        "296f0f1ce9f9c36d5f9a4dc32625091e8588c5462222ed1e85896cb755302f1e",
    ),
    (
        "contracts/work-order.v1.schema.json",
        "8eab09857e33bd675a59f2a2db29483e2c0878c075cd85bbfa62c64f35a6a259",
    ),
];

#[test]
fn the_frozen_contracts_and_the_corpus_keep_their_exact_bytes() {
    for (relative, pinned) in FROZEN {
        assert_eq!(digest(relative), pinned, "{relative} bytes moved");
    }
    // The newly minted v2 host contract is pinned from birth, so dropping
    // its digest from `FROZEN` fails here naming the file.
    assert!(
        FROZEN
            .iter()
            .any(|(relative, _)| *relative == "contracts/host.v2.schema.json"),
        "contracts/host.v2.schema.json is not pinned in FROZEN"
    );
    assert!(
        FROZEN
            .iter()
            .any(|(relative, _)| *relative == "contracts/host.v3.schema.json"),
        "contracts/host.v3.schema.json is not pinned in FROZEN"
    );
    // The production table is read-only too, and it is not a contract
    // file, so it is pinned separately by the same rule.
    assert_eq!(
        digest("policy/phase-machine.json"),
        "e0b3e9338745dd07685ef8a2182345f9f78df2b4e80203a498779c305e1e90ee",
    );
}

/// Compare the `contracts/` entries of `pinned` against `tree`: every contract
/// file must be pinned once, and no stale contract entry may remain.
fn frozen_contract_findings(pinned: &[(&str, &str)], tree: &BTreeSet<String>) -> Vec<String> {
    let mut findings = Vec::new();
    let mut seen = BTreeSet::new();
    for &(relative, _) in pinned {
        if !relative.starts_with("contracts/") {
            continue;
        }
        if !seen.insert(relative.to_string()) {
            findings.push(format!("{relative}: pinned more than once in FROZEN"));
        }
    }
    for missing in tree.difference(&seen) {
        findings.push(format!("{missing}: contract file is not pinned in FROZEN"));
    }
    for extra in seen.difference(tree) {
        findings.push(format!(
            "{extra}: pinned in FROZEN, but no such file exists under contracts/"
        ));
    }
    findings
}

/// Decision 0082 ruling 3: the `contracts/` entries of `FROZEN` equal every
/// file under `contracts/` (excluding only top-level `README.md`), so a new
/// contract file landed under any name without its digest fails naming it.
#[test]
fn the_frozen_list_covers_every_contract_schema_file() {
    let findings = frozen_contract_findings(&FROZEN, &contracts_tree::files(&workspace()));
    assert_eq!(
        findings,
        Vec::<String>::new(),
        "FROZEN drifted from contracts/"
    );
}

/// Removal control for decision 0082 ruling 3: dropping a file from
/// `FROZEN`, duplicating one, pinning a nonexistent file, or landing an
/// unpinned file under another suffix each fails naming the file.
#[test]
fn dropping_or_duplicating_a_frozen_entry_fails_naming_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("README.md"),
        "# contracts
",
    )
    .unwrap();
    std::fs::write(dir.path().join("a.v1.schema.json"), "{}").unwrap();
    std::fs::write(dir.path().join("stray.json"), "{}").unwrap();
    let tree = contracts_tree::files_in(dir.path());
    assert_eq!(
        tree,
        BTreeSet::from([
            "contracts/a.v1.schema.json".to_string(),
            "contracts/stray.json".to_string(),
        ])
    );

    let dropped = [
        ("contracts/a.v1.schema.json", "00"),
        ("fixtures/evaluator/corpus.ndjson", "11"),
    ];
    assert_eq!(
        frozen_contract_findings(&dropped, &tree),
        vec!["contracts/stray.json: contract file is not pinned in FROZEN"]
    );
    let duplicated_and_extra = [
        ("contracts/a.v1.schema.json", "00"),
        ("contracts/a.v1.schema.json", "00"),
        ("contracts/stray.json", "11"),
        ("contracts/c.v1.schema.json", "22"),
    ];
    assert_eq!(
        frozen_contract_findings(&duplicated_and_extra, &tree),
        vec![
            "contracts/a.v1.schema.json: pinned more than once in FROZEN",
            "contracts/c.v1.schema.json: pinned in FROZEN, but no such file exists under contracts/",
        ]
    );
}
