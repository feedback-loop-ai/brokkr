//! Real driver, with the controller's bidirectional MSP traffic and log.
use super::*;
use crate::opencode_driver::launch;

const SERVER: &str = r#"#!/usr/bin/env python3
import json, os, subprocess, sys, uuid
from pathlib import Path
load = lambda name: json.loads(Path(name).read_text())
dump = json.dumps
mode = Path('scenario').read_text()
pin = 'muse-ember-1.1' if mode in ('ember','drift') else 'muse-spark-1.3'
if sys.argv[1] == '--version':
    print('muse 1.4.28')
    sys.exit()
if sys.argv[1] == 'export':
    assert sys.argv[2] == '--session' and sys.argv[4] == '--out'
    sid = sys.argv[3]
    log = Path(os.environ['XDG_DATA_HOME']) / 'muse/sessions/2026/12/28' / sid / 'session.jsonl'
    # No MSP export was recorded. Use the measured 1.4.28 export wrappers
    # around the corresponding durable rows, including the retained frame.
    doc = load('template')
    frames = doc['events'][:2]
    doc['events'] = []
    for line in log.read_text().splitlines():
        row = json.loads(line)
        frame = 'retained_frame' in row
        event = frames[0 if frame else 1].copy()
        event['envelope'] = row
        if not frame:
            event['recorded_at'] = row['recorded_at']
            event['derived']['session_id'] = sid
        doc['events'].append(event)
    doc['sessions'][0].update(session_id=sid, root_session_id=sid)
    if mode == 'export-exit': sys.exit(1)
    if mode == 'absent': sys.exit()
    if mode == 'locator': log.parents[1].rename(log.parents[2] / '8')
    if mode == 'gap': doc['diagnostics'].update(gaps=1,omitted_live_only=1)
    if mode == 'seen-gap': doc['sessions'][0]['saw_history_gap']=True
    if mode == 'short': doc['events'].pop()
    if mode == 'history':
        doc['events'][1]['recorded_at'] += 1
    if mode == 'export':
        doc['events'][-1]['envelope']['sequence'] += 1
    Path(sys.argv[5]).write_text('{' if mode=='malformed' else dump(doc))
    print("exported")
    sys.exit()
assert sys.argv[1:] == ['serve','--provider','meta','--model',pin,'--preset','empty',
    '--disable-sandbox','--contributor-mode','off','-c','telemetry.enabled=false','-c','approval_judge=false']
home = Path(os.environ['HOME'])
assert Path.cwd() not in home.parents
assert Path(os.environ['XDG_CONFIG_HOME']) == home / '.config'
assert (home / '.config/muse/auth.json').is_symlink()
assert 'hooks' not in load(home / '.config/muse/settings.json')
assert 'META_API_KEY' not in os.environ
assert [os.environ[k] for k in ('MUSE_EXPERIMENTAL_SESSION_MCP_ADMISSION',
    'MUSE_DISABLE_APPROVAL_JUDGE','MUSE_TELEMETRY')] == ['1','1','0']
def send(msg):
    print(dump(msg),flush=True)
def receive(method):
    msg = json.loads(input())
    assert msg['jsonrpc']=='2.0' and msg['method']==method
    with open('received','a') as f:
        print(method,file=f)
    return msg['params']
def wire(name):
    return [json.loads(line)['msg'] for line in Path(name).read_text().splitlines()]
cold = wire('cold')
params = receive('initialize')
assert params['clientInfo']['name']=='brokkr' and params['capabilities']==cold[0]['params']['capabilities']
if mode == 'early': send(cold[4])
if mode == 'stable': cold[1]['result']['experimentalApi']=False
if mode == 'grant':
    cold[1]['result']['grantedCapabilities'] = []
send(cold[1])
receive('initialized')
request = json.loads(input())
resume = request['method']=='session/resume'
assert resume or request['method']=='session/start'
params = request['params']
assert uuid.UUID(params['commandId']).version == 7
assert params['workspaceRoot']==os.getcwd() and params['modelId']==pin
assert ('approvalMode' not in params if resume else params['approvalMode']=='allowAll')
config = params['config']
assert config['admitSessionMcpServers'] and list(config['mcpServers'])==['engine']
server = config['mcpServers']['engine']
assert server['transport']=='stdio' and server['mode']=='required' and server['env']=={}
assert Path(server['command']).is_absolute() and server['args'][:2]==['hands','serve']
if mode=='unserved':
    send(wire('nogate')[-1])
    sys.exit()
def workspace():
    args = {'command': '''echo '{"result":"complete"}' >result.json && echo served'''}
    requests = [
        {'id':1,'method':'initialize','params':{'protocolVersion':'2025-06-18'}},
        {'method':'notifications/initialized'},
        {'id':2,'method':'tools/list'},
        {'id':3,'method':'tools/call','params':{'name':'workspace','arguments':args}},
    ]
    completed = subprocess.run([server['command'], *server['args']], check=True, text=True,
        input=''.join(dump(dict(r,jsonrpc='2.0'))+'\n' for r in requests),stdout=subprocess.PIPE)
    replies = [json.loads(line) for line in completed.stdout.splitlines()]
    assert [r['id'] for r in replies] == [1,2,3] and 'result' in replies[0]
    assert [t['name'] for t in replies[1]['result']['tools']] == ['workspace']
    result = replies[2]['result']
    text = result['content'][0]['text']
    assert not result.get('isError') and 'served' in text and text.endswith('[exit code: 0]')
    return dump(args), text
rows = wire('warm') if resume else cold
if resume:
    rows = json.loads(dump(rows).replace(cold[8]['params']['commandId'],Path('prior').read_text()))
rows = json.loads(dump(rows).replace('muse-spark-1.3',pin))
if mode=='missing-mode': del rows[4]['params']['mode']
if mode=='missing-root': del rows[5]['params']['workspaceRoot']
if mode=='setup': rows[6]['params']['session']['modelId']='muse-ember-1.1'
if mode=='approval': rows[4]['params']['mode']='ask'
if mode=='branch-root': rows[5]['params']['workspaceRoot']='/wrong'
if mode=='branch': rows[5]['params']['sessionId']='wrong'
if mode=='last-id': rows[5]['result']['lastTurn']['turnId']='wrong'
if mode=='last-failed': rows[5]['result']['lastTurn']['terminal']='failed'
if mode=='items': rows[5]['result']['history']['items'][0]['text']='wrong'
if mode=='snapshot': rows[5]['result']['history']['mode']='snapshot'
if mode=='duplicate':
    items=rows[5]['result']['history']['items']
    items.append(items[0])
if mode=='empty-history': rows[5]['result']['history']['items']=[]
if mode=='wrong-turn':
    for item in rows[5]['result']['history']['items']: item['turnId']='wrong'
if mode=='no-history': del rows[5]['result']['history']
def project(s):
    if mode=='hands' and Path('exchange').exists():
        args,output=load('exchange')
        s=s.replace('sentinel_ping','workspace').replace(dump('{"note": "cold"}'),dump(args))
        s=s.replace(dump('PONG-engine'),dump(output))
    return s
session = next(m['result']['session'] for m in rows if m.get('id')==2 and 'result' in m)
old = session['sessionId']
sid = params.get('sessionId',old)
root = session['workspaceRoot']
for m in rows[4:]:
    if m.get('method')=='turn/start':
        break
    if m.get('id')==2:
        if mode=='bad-root': session['kind']='child'
        if mode=='moved': session['workspaceRoot']='/wrong'
        if mode=='builtins': m['result']['appliedBuiltInTools']=['muse.bash']
        if mode=='premature': send(next(r for r in cold if r.get('method')=='turn/started'))
        key='admittedSessionMcpServers'
        if mode=='missing': del m['result'][key]
        if mode=='other': m['result'][key]=['other']
        if mode=='extra': m['result'][key].append('extra')
    send(json.loads(project(dump(m)).replace(old,sid).replace(root,os.getcwd())))
turn = receive('turn/start')
assert 'mcp__engine__workspace' in turn['input'][0]['text']
assert turn['sessionId']==sid and turn['reasoningEffort']=='low'
assert turn['input'][0]['type']=='text' and 'Answer' in turn['input'][0]['text']
assert uuid.UUID(turn['commandId']).version==7 and turn['commandId']!=params['commandId']
orig = m['params']['commandId']
if not resume: Path('prior').write_text(turn['commandId'])
if mode=='hands' and not resume:
    Path('exchange').write_text(dump(workspace()))
def retarget(s):
    return project(s).replace('muse-spark-1.3',pin).replace(old,sid).replace(orig,turn['commandId']).replace(root,os.getcwd())
for msg in rows[rows.index(m)+1:]:
    method=msg.get('method')
    data=msg.get('params',{})
    if 'result' in msg:
        if mode=='ids': msg['result']['turnId']=old
        if mode=='queued': msg['result']['startedNewTurn']=False
        if mode=='rpc': msg['id']=2
    if mode=='late' and method=='turn/started':
        msg['method']='session/started'
    if mode=='native' and method=='item/started' and data['item']['kind']=='toolCall':
        data['item']['tool']='muse.bash'
    if mode=='child' and method=='item/started' and data['item']['kind']=='reminderChild':
        data['item']['reminderAgentId']='other'
    if mode=='pin' and method=='session/tokenUsage':
        data['modelId']='different'
    if method=='turn/completed':
        if mode=='config':
            failure=wire('bad')[-1]['params']
            data.update(terminal=failure['terminal'],error=failure['error'])
        if mode in ('failed','cancelled'):
            msg['method']='turn/'+mode
    send(json.loads(retarget(dump(msg))))
if mode=='trailing': send(json.loads(retarget(dump(cold[15]))))
assert not sys.stdin.read()
log = Path(os.environ['XDG_DATA_HOME']) / 'muse/sessions/2026/12/28' / sid / 'session.jsonl'
log.parent.mkdir(parents=True,exist_ok=True)
with log.open('a') as out:
    for line in Path('both').read_text().splitlines():
        row=json.loads(line)
        if mode=='frame' and 'children' in row: row['retained_frame']='unverified'
        seq=row.get('sequence',1)
        if (seq>93)!=resume: continue
        if mode=='regress' and seq==94: row['sequence']=1
        if mode=='judge' and seq==59: row['payload']['event']['policy_decision']='allow:llm_judge'
        if mode=='outcome' and seq==63: row['payload']['record']['outcome']['kind']='failed'
        if mode=='no-children' and seq==1: del row['children']
        if mode=='schema' and seq==1: row['frame_schema_version']=2
        if mode=='empty' and seq==1: row['children']=[]
        if mode=='wrapper' and seq==1: row['extra']=True
        if mode=='nested' and seq==1: row['children'][0]['extra']=True
        if mode=='outer-model' and seq==1: row['model']='different'
        if mode=='nested-label' and seq==1: row['children'][0]['display_label']='wrong'
        if mode in ('ember','drift') and seq>=97:
            if seq==97:
                change=next(e['envelope'] for e in load('models')['events']
                    if e['envelope'].get('payload_type')=='runtime.model_reconfigure.completed')
                change.update(sequence=seq,stream=dict(kind='session',id=sid))
                if mode=='drift': change['payload']['record']['previous']['model_id']='different'
                print(dump(change),file=out)
            row['sequence']+=1
        if mode=='label' and seq==24: row['payload']['record']['display_label']='wrong'
        if mode=='leak' and seq==59: row['payload']['event']['operation']='tool:muse.bash'
        if mode=='hidden' and seq==84: row['payload']['event']['task_kind']='reminder.agent.other'
        if mode=='child-tool' and seq==89: row['payload']['event']['record']['usage_family']='tool'
        if mode=='run-task' and seq==41: row['payload']['kind']='run'
        if mode=='task-run' and seq==49: row['payload'].update(kind='task',task_id='unexpected')
        if mode=='count' and seq==89: row['payload']['event']['record']['quantity']['input_tokens']+=1
        if mode=='resume' and seq==99: row['payload']['record']['resumed_from_sequence']-=1
        print(retarget(dump(row)),file=out)
if mode!='hands': Path('result.json').write_text('{"result":"complete"}')
"#;

fn fixture() -> Fake {
    let fake = Fake::new();
    for (name, file) in [
        (
            "cold",
            "cap-l3-msp-admitted-untrusted-hostile-cold.wire.jsonl",
        ),
        (
            "warm",
            "cap-l3-msp-admitted-untrusted-hostile-rejoin.wire.jsonl",
        ),
        (
            "both",
            "cap-l3-msp-admitted-untrusted-hostile.session.jsonl",
        ),
        ("models", "live-l2-export.json"),
        ("bad", "cap-l3-msp-bad-cmd-required.wire.jsonl"),
        ("nogate", "cap-l3-msp-no-gate-untrusted.wire.jsonl"),
        ("template", "cap-si2-hostile-repo-untrusted-l2-export.json"),
    ] {
        fs::write(fake.root.join(name), recording(file)).unwrap();
    }
    fs::write(fake.root.join("fake-muse"), SERVER).unwrap();
    fake
}

fn visit(fake: &Fake, scenario: &str, offer: Option<&Value>) -> AttemptReport {
    fs::write(fake.root.join("scenario"), scenario).unwrap();
    fs::write(fake.root.join("received"), "").unwrap();
    fake.visit(offer, true, true)
}

fn success(report: &AttemptReport, input: u64) {
    let AttemptOutcome::Succeeded { result } = &report.outcome else {
        panic!("{report:?}")
    };
    assert_eq!(result["input_tokens"], input);
    assert_eq!(result["output_tokens"], input / 5);
    assert_eq!(result["cache_read_tokens"], input * 7 / 100);
    assert_eq!(result["reasoning_output_tokens"], input / 20);
}

#[test]
fn boxed_start_and_rejoin_account_for_the_goal_child() {
    if !process::in_its_own_engine(
        "muse_driver::boxed::boxed_start_and_rejoin_account_for_the_goal_child",
    ) {
        return;
    }
    let fake = fixture();
    // Keep the recorded projection running where a second box cannot
    // be created. On a namespace host only the server writes the result.
    let scenario = if crate::namespace::can_create_namespace() {
        "hands"
    } else {
        "ok"
    };
    let first = visit(&fake, scenario, None);
    success(&first, 600);
    if scenario == "hands" {
        assert_eq!(
            fs::read_to_string(fake.root.join("result.json"))
                .unwrap()
                .trim(),
            r#"{"result":"complete"}"#
        );
    }
    let cold = launch(&first);
    assert_eq!(cold["launch"], "cold");
    let second = visit(&fake, scenario, Some(cold));
    success(&second, 500);
    let warm = launch(&second);
    assert_eq!(warm["root_session"], cold["root_session"]);
    assert_eq!(warm["transcript"], cold["transcript"]);
    assert_eq!(warm["launch"], "resumed");
}

#[derive(Clone, Copy)]
enum Failure {
    Admission,
    Msp,
    Session,
    Hidden,
    Log,
    Export,
    Turn,
    Continuity,
    Model,
    Label,
}

fn refused(report: AttemptReport, scenario: &str, expected: Failure) {
    // A post-spawn driver error has no pre-session refusal class.
    assert_eq!(report.outcome, AttemptOutcome::Indeterminate {
        reason:"driver exited after accepting, before a result — attempt cannot be established as complete".into()
    }, "{scenario}: {report:?}");
    assert!(report.refusal.is_none() && report.refused.is_none());
    assert_eq!(report.cleanup, Cleanup::Settled);
    let diagnostic = match expected {
        Failure::Admission => "MSP did not grant sessionMcp or admit exactly the required engine",
        Failure::Msp => "MSP refused or returned an invalid response",
        Failure::Session => "stream does not name one session in the measured schema",
        Failure::Hidden => "reported a hidden model call",
        Failure::Log => "session log could not be read or verified for the turn",
        Failure::Export => "export could not be read or verified for the turn",
        Failure::Turn => "MSP turn failed or was cancelled",
        Failure::Continuity => "did not confirm the prior turn",
        Failure::Model => "pin 'muse-spark-1.3' differs from reported model 'different'",
        Failure::Label => "pin 'muse-spark-1.3' differs from reported model label 'wrong'",
    };
    assert_eq!(
        report.stderr,
        format!("muse {diagnostic}; the command was spawned, so no result is sent\n"),
        "{scenario}"
    );
}

#[test]
fn boxed_refuses_unadmitted_sessions_before_turn_start() {
    if !process::in_its_own_engine(
        "muse_driver::boxed::boxed_refuses_unadmitted_sessions_before_turn_start",
    ) {
        return;
    }
    let fake = fixture();
    for mode in [
        "grant",
        "stable",
        "missing",
        "extra",
        "other",
        "builtins",
        "unserved",
        "early",
        "premature",
        "missing-root",
        "missing-mode",
        "setup",
        "approval",
        "branch-root",
        "branch",
        "bad-root",
        "moved",
    ] {
        let report = visit(&fake, mode, None);
        let reason = match mode {
            "unserved" | "early" | "premature" => Failure::Msp,
            "missing-root" | "missing-mode" | "setup" | "approval" | "branch" | "branch-root"
            | "bad-root" | "moved" => Failure::Session,
            _ => Failure::Admission,
        };
        refused(report, mode, reason);
        let seen = fs::read_to_string(fake.root.join("received")).unwrap();
        assert!(!seen.contains("turn/start"), "{mode}");
    }
}

#[test]
fn boxed_rejects_failed_turns_and_conflicting_evidence() {
    if !process::in_its_own_engine(
        "muse_driver::boxed::boxed_rejects_failed_turns_and_conflicting_evidence",
    ) {
        return;
    }
    let fake = fixture();
    for (mode, reason) in [
        ("trailing", Failure::Msp),
        ("judge", Failure::Hidden),
        ("outcome", Failure::Log),
        ("empty", Failure::Log),
        ("schema", Failure::Log),
        ("no-children", Failure::Log),
        ("export-exit", Failure::Msp),
        ("wrapper", Failure::Log),
        ("nested", Failure::Log),
        ("outer-model", Failure::Model),
        ("nested-label", Failure::Label),
        ("rpc", Failure::Msp),
        ("ids", Failure::Msp),
        ("queued", Failure::Msp),
        ("absent", Failure::Export),
        ("malformed", Failure::Export),
        ("frame", Failure::Log),
        ("gap", Failure::Export),
        ("seen-gap", Failure::Export),
        ("short", Failure::Log),
        ("locator", Failure::Log),
        ("late", Failure::Msp),
        ("run-task", Failure::Log),
        ("task-run", Failure::Log),
        ("child-tool", Failure::Hidden),
        ("config", Failure::Turn),
        ("cancelled", Failure::Turn),
        ("failed", Failure::Turn),
        ("native", Failure::Msp),
        ("child", Failure::Hidden),
        ("hidden", Failure::Hidden),
        ("count", Failure::Hidden),
        ("leak", Failure::Hidden),
        ("pin", Failure::Model),
        ("label", Failure::Label),
        ("export", Failure::Export),
    ] {
        refused(visit(&fake, mode, None), mode, reason);
    }
}

#[test]
fn boxed_requires_ordered_prior_export_and_terminal() {
    if !process::in_its_own_engine(
        "muse_driver::boxed::boxed_requires_ordered_prior_export_and_terminal",
    ) {
        return;
    }
    for mode in [
        "resume",
        "history",
        "regress",
        "last-id",
        "last-failed",
        "items",
        "no-history",
        "empty-history",
        "snapshot",
        "duplicate",
        "wrong-turn",
    ] {
        let fake = fixture();
        let cold = visit(&fake, "ok", None);
        success(&cold, 600);
        refused(
            visit(&fake, mode, Some(launch(&cold))),
            mode,
            Failure::Continuity,
        );
    }
}

#[test]
fn boxed_rejoin_verifies_both_pins() {
    if !process::in_its_own_engine("muse_driver::boxed::boxed_rejoin_verifies_both_pins") {
        return;
    }
    for mode in ["ember", "drift"] {
        let mut fake = fixture();
        let cold = visit(&fake, "ok", None);
        success(&cold, 600);
        fake.pin = "muse-ember-1.1";
        let warm = visit(&fake, mode, Some(launch(&cold)));
        if mode == "ember" {
            success(&warm, 500);
            assert_eq!(launch(&warm)["launch"], "resumed");
        } else {
            refused(warm, mode, Failure::Model);
        }
    }
}
