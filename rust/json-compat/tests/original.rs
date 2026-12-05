use chart_json_compat::{dumps, Layout};
use serde_json::Value;
use std::{path::Path, process::Command};

// 개발 전용: 임시 입출력·사용자 파일·인터넷을 전혀 쓰지 않는 표준 JSON 원본 두 실행.
const ORIGINAL: &str = r#"
import json, struct, math
lines = ['[true,null,false,{},[],[null],-0,-0.0,1000000000000000.25,1000000000000000.75]',
         '{"큰 정수":1234567890123456789012345678901234567890,"b":1.0,"a":-1e-320}',
         json.dumps({'한글😀\x7f': ['나\n\r\t\b\f\\\"','\u2028\u2029\x00\x1f','\x7f',0,[]], 'a\x7f': {'z': None,'a':False}},ensure_ascii=True),
         '[0.0,-0.0,1e-4,1e-5,1e-6,1e-7,1e-323,5e-324,1e15,1e16,1e17,1.7976931348623157e308,9007199254740993]',
         '{"c":2,"b":3,"c":4,"a":5}']
x = 7
for i in range(4096):
    x = (x*6364136223846793005+1442695040888963407)&((1<<64)-1)
    f = struct.unpack('>d', x.to_bytes(8,'big'))[0]
    if math.isfinite(f): lines.append(repr(f))
for raw in lines:
    v = json.loads(raw)
    print(json.dumps([raw,json.dumps(v,ensure_ascii=False,allow_nan=False),json.dumps(v,sort_keys=True,separators=(',',':'),allow_nan=False)]))
"#;

fn original() -> Vec<u8> {
    let r = Command::new("python3")
        .args(["-I", "-S", "-B", "-c", ORIGINAL])
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")))
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    r.stdout
}
#[test]
fn body_and_revision_match_two_original_runs() {
    let baseline = original();
    assert_eq!(baseline, original());
    let mut count = 0;
    for line in std::str::from_utf8(&baseline).unwrap().lines() {
        let row: [String; 3] = serde_json::from_str(line).unwrap();
        let v: Value = serde_json::from_str(&row[0]).unwrap();
        assert_eq!(dumps(&v, Layout::Body).unwrap(), row[1], "{}", row[0]);
        assert_eq!(dumps(&v, Layout::Revision).unwrap(), row[2], "{}", row[0]);
        count += 1;
    }
    assert!(count > 4000);
    eprintln!("원본 두 번·두 직렬화 형식: {count}건");
}
#[test]
fn rejects_float_overflow_without_losing_large_integers() {
    assert!(dumps(&serde_json::from_str("1e999").unwrap(), Layout::Revision).is_err());
    let n = "44444444444444444444444444444444444444444444444444";
    assert_eq!(
        dumps(&serde_json::from_str(n).unwrap(), Layout::Body).unwrap(),
        n
    );
}
