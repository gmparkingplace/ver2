//! 제품은 정적 표만 사용한다. 시험은 종목 전체와 정규화 경계를 실제 원본 두 번과 대조한다.
use chart_market_universe::{is_coin, is_kr, market_of, name, norm_code, COINS, NAMES, UNIVERSE};
use std::{path::Path, process::Command};
#[test]
fn all_names_aliases_markets_and_unicode_against_original_twice() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    if !root.join("scripts/universe.py").exists() {
        eprintln!(
            "건너뜀: 기존 언어 삭제됨(백업·동결 기록은 verification에 있음): scripts/universe.py"
        );
        return;
    }
    let code = r#"import sys
sys.path.insert(0,sys.argv[1]);import universe as u
for k,v in u.NAMES.items():print('n',k,v,sep='|')
for k in u.COINS:print('c',k,sep='|')
for k in u.UNIVERSE:print('u',k,sep='|')
for k in [*u.NAMES,*u.COIN_ALIAS,*u.NAMES.values(),*sys.argv[2:]]:
 s=u.norm_code(k);print(s,u.NAMES.get(s,s),int(u.is_kr(s)),int(u.is_coin(s)),*u.market_of(s),sep='|')"#;
    let extra = [
        "\u{1c}tesla\u{1f}",
        "１２３４５６",
        "½½½½½½",
        "²²²²²²",
        "12345",
        " ",
        "abc.kq",
        " new-usd ",
        "ß",
        " aaPl ",
        "\u{11f51}\u{11f52}\u{11f53}\u{11f54}\u{11f55}\u{11f56}",
    ];
    let run = || {
        let o = Command::new("python3")
            .args(["-I", "-B", "-c", code])
            .arg(root.join("scripts"))
            .args(extra)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        assert!(o.stderr.is_empty());
        String::from_utf8(o.stdout).unwrap()
    };
    let expected = run();
    assert_eq!(expected, run());
    let mut lines = String::new();
    for (k, v) in NAMES {
        lines += &format!("n|{k}|{v}\n");
    }
    for k in COINS {
        lines += &format!("c|{k}\n");
    }
    for k in UNIVERSE {
        lines += &format!("u|{k}\n");
    }
    for raw in NAMES
        .iter()
        .map(|p| p.0)
        .chain(COINS.iter().map(|s| s.strip_suffix("-USD").unwrap()))
        .chain(NAMES.iter().map(|p| p.1))
        .chain(extra)
    {
        let s = norm_code(raw);
        let (z, i, g) = market_of(&s);
        lines += &format!(
            "{s}|{}|{}|{}|{z}|{i}|{g}\n",
            name(&s),
            is_kr(&s) as u8,
            is_coin(&s) as u8
        );
    }
    assert_eq!(lines, expected);
}
