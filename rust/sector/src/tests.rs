use super::*;
use serde_json::json;

fn bars(prices: &[f64]) -> Value {
    json!(prices
        .iter()
        .enumerate()
        .map(|(i, p)| json!({
            "time":format!("2024-01-{:02}",i+1),"open":p,"high":p,"low":p,"close":p,"volume":0
        }))
        .collect::<Vec<_>>())
}

fn config() -> Value {
    json!({"drawdownWindow":4,"maWindow":2,"shortWindow":1,"midWindow":2,
        "longWindow":3,"breadthWindow":2,"breadthChangeWindow":1})
}

fn request(prices: &[f64]) -> Value {
    json!({"op":"sectors","asOf":"2024-01-04","benchmark":"SPY",
        "bars":{"SPY":bars(&[100.0;4]),"XLK":bars(prices)},"config":config()})
}

fn first(req: &Value) -> Value {
    run(req).unwrap()["sectors"][0].clone()
}

fn bundle_req() -> Value {
    json!({"op":"bundle","asOf":"2024-01-04","sector":"XLK","config":config(),
        "bars":{"A":bars(&[1.,2.,3.,4.]),"B":bars(&[1.,2.,3.,4.]),
            "C":bars(&[4.,3.,2.,1.]),"D":[],"E":bars(&[1.])},
        "groups":[{"name":"합성 묶음","symbols":["E","D","C","B","A"]}]})
}

fn observe_bundle_req() -> Value {
    json!({"op":"observe","asOf":"2024-01-04","benchmark":"SPY",
        "sectorSymbols":["XLK"],"config":config(),
        "bars":{"SPY":bars(&[100.;4]),"XLK":bars(&[100.,90.,70.,80.]),
            "SYN1":bars(&[1.,2.,3.,4.]),"SYN2":bars(&[1.,2.,3.,4.]),
            "SYN3":bars(&[1.,2.,3.,4.]),"SYN4":bars(&[4.,3.,2.,1.]),
            "SYN5":bars(&[4.,3.,2.,1.]),"SYN6":bars(&[4.,3.,2.,1.])},
        "bundles":{"XLK":[
            {"name":"합성 상승","symbols":["SYN1","SYN2","SYN3"]},
            {"name":"합성 하락","symbols":["SYN4","SYN5","SYN6"]}]}})
}

fn observe_req(prices: &[f64]) -> Value {
    let mut r = request(prices);
    r["op"] = json!("observe");
    r["sectorSymbols"] = json!(["XLK"]);
    r
}

#[test]
fn 미래_봉을_거절한다() {
    let mut r = request(&[100.; 4]);
    r["asOf"] = json!("2024-01-03");
    assert!(run(&r).unwrap_err().contains("미래"));
}

#[test]
fn 상승을_선도로_관찰한다() {
    let v = first(&request(&[100., 110., 120., 130.]));
    assert_eq!(v["state"], "leading");
    assert_eq!(v["reason"], "선도");
    assert_eq!(v["returnLong"], 0.3);
    assert_eq!(v["aboveMa"], true);
}

#[test]
fn 낙폭과_후퇴는_부진_지속이다() {
    assert_eq!(first(&request(&[100., 90., 80., 70.]))["state"], "lagging");
}

#[test]
fn 낙폭과_후퇴_중_최근_개선은_회복_관찰이다() {
    assert_eq!(
        first(&request(&[100., 90., 70., 80.]))["state"],
        "recovering"
    );
}

#[test]
fn 창_부족은_불충분이다() {
    let mut r = request(&[100.; 4]);
    r["config"]["longWindow"] = json!(4);
    let v = first(&r);
    assert_eq!(v["state"], "insufficient");
    assert_eq!(v["reason"], "window-short");
    assert!(v["drawdown"].is_null());
    assert!(v["aboveMa"].is_null());
}

#[test]
fn 벤치마크_날짜_불일치를_구분한다() {
    let mut r = request(&[100.; 4]);
    r["bars"]["SPY"].as_array_mut().unwrap().pop();
    assert_eq!(first(&r)["reason"], "benchmark-date-missing");
    // 양쪽 기준일과 봉 개수는 같아도 중간 거래일이 다르면 거절한다.
    r["asOf"] = json!("2024-01-05");
    r["bars"]["SPY"] = bars(&[100.; 5]);
    r["bars"]["SPY"].as_array_mut().unwrap().remove(2);
    r["bars"]["XLK"] = bars(&[100.; 5]);
    r["bars"]["XLK"].as_array_mut().unwrap().remove(1);
    assert_eq!(first(&r)["reason"], "benchmark-date-missing");
}

#[test]
fn 정확한_문턱_동점은_포함한다() {
    let mut r = request(&[100., 90., 80., 75.]);
    r["config"]["deepDrawdown"] = json!(-0.25);
    r["config"]["behind"] = json!(-0.25);
    assert_eq!(first(&r)["state"], "lagging");
    r["bars"]["XLK"] = bars(&[100., 105., 110., 125.]);
    r["config"]["lead"] = json!(0.25);
    assert_eq!(first(&r)["state"], "leading");
    // 이진수로 정확한 경계로 두 조건의 등호를 검증한다.
    r["bars"]["XLK"] = bars(&[100., 90., 60., 75.]);
    r["config"]["improve"] = json!(0.25);
    assert_eq!(first(&r)["state"], "recovering");
}

#[test]
fn 참여도_분모와_구성원_합계가_맞는다() {
    let out = run(&bundle_req()).unwrap();
    let g = &out["groups"][0];
    assert_eq!(g["members"], 5);
    assert_eq!(g["evaluated"], 3);
    assert_eq!(g["above"], 2);
    assert_eq!(g["below"], 1);
    assert_eq!(g["insufficient"], 2);
    assert_eq!(
        g["members"].as_u64().unwrap(),
        g["above"].as_u64().unwrap()
            + g["below"].as_u64().unwrap()
            + g["insufficient"].as_u64().unwrap()
    );
    assert_eq!(g["breadth"], 0.6667);
    assert_eq!(out["summary"]["breadth"], 0.6667);
    assert_eq!(out["members"][0]["symbol"], "A");
    assert_eq!(out["members"][3]["reason"], "no-bars");
    assert_eq!(out["members"][4]["reason"], "date-missing");
}

#[test]
fn 그룹_사이와_안의_겹침을_거절한다() {
    let mut r = bundle_req();
    r["groups"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"겹침","symbols":["A"]}));
    assert!(run(&r).unwrap_err().contains("중복"));
    r["groups"] = json!([{"name":"겹침","symbols":["A","A"]}]);
    assert!(run(&r).unwrap_err().contains("중복"));
}

#[test]
fn 잘못된_가격과_중복_날짜와_음수_거래량을_거절한다() {
    for (key, value) in [
        ("low", json!(101)),
        ("high", json!(99)),
        ("volume", json!(-1)),
        ("close", Value::Null),
        ("time", json!("2023-02-29")),
    ] {
        let mut r = request(&[100.; 4]);
        r["bars"]["XLK"][0][key] = value;
        assert!(run(&r).is_err(), "{key}");
    }
    let mut r = request(&[100.; 4]);
    r["bars"]["XLK"][1]["time"] = json!("2024-01-01");
    assert!(run(&r).is_err());
}

#[test]
fn 같은_입력은_바이트까지_같다() {
    let r = bundle_req();
    let a = serde_json::to_string(&run(&r).unwrap()).unwrap();
    let b = serde_json::to_string(&run(&r).unwrap()).unwrap();
    assert_eq!(a, b);
}

#[test]
fn 통합_관찰의_우선순위는_최근_개선_내림차순과_심볼순이다() {
    let mut r = request(&[100., 90., 70., 80.]);
    r["op"] = json!("observe");
    r["sectorSymbols"] = json!(["XLK", "XLF", "XLV", "XLE"]);
    r["bars"]["XLF"] = bars(&[100., 90., 70., 80.]);
    r["bars"]["XLV"] = bars(&[100., 90., 60., 80.]);
    r["bars"]["XLE"] = bars(&[100., 90., 60., 80.]);
    for s in ["SYN1", "SYN2", "SYN3", "SYN4", "SYN5", "SYN6"] {
        r["bars"][s] = bars(&[1., 2., 3., 4.]);
    }
    let groups = json!([
        {"name":"합성 A","symbols":["SYN3","SYN2","SYN1"]},
        {"name":"합성 B","symbols":["SYN6","SYN5","SYN4"]}
    ]);
    r["bundles"] = json!({
        "XLK":groups.clone(),
        "XLF":groups.clone(),
        "XLV":groups
    });
    let out = run(&r).unwrap();
    assert_eq!(out["focus"], json!(["XLV", "XLF", "XLK"]));
    assert!(out["sectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["symbol"] == "XLE")
        .unwrap()["bundle"]
        .is_null());
}

#[test]
fn 섹터는_심볼_오름차순이다() {
    let mut r = request(&[100.; 4]);
    r["bars"]["XLF"] = bars(&[100.; 4]);
    r["bars"]["XLC"] = bars(&[100.; 4]);
    assert_eq!(
        run(&r).unwrap()["sectors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["symbol"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["XLC", "XLF", "XLK"]
    );
}

#[test]
fn 설정_오타와_범위_위반을_거절한다() {
    let mut r = request(&[100.; 4]);
    r["config"]["maWindows"] = json!(2);
    assert!(run(&r).unwrap_err().contains("maWindows"));
    for value in [json!(0), json!(2501), json!(1.5), json!(-1), Value::Null] {
        r["config"] = json!({"maWindow":value});
        assert!(run(&r).is_err());
    }
    r["config"] = Value::Null;
    assert!(run(&r).is_err());
    r["config"] = json!({"lead":"0.05"});
    assert!(run(&r).is_err());
}

#[test]
fn 반올림은_경계_비교_뒤에만_적용한다() {
    let mut r = request(&[10000., 11000., 12000., 12499.6]);
    r["config"]["lead"] = json!(0.25);
    let out = first(&r);
    assert_eq!(out["relLong"], 0.25);
    assert_eq!(out["state"], "neutral");
    assert_eq!(bars::rounded(0.12345), 0.1235);
    assert_eq!(bars::rounded(-0.12345), -0.1235);
    assert_eq!(bars::rounded(-0.000001).to_bits(), 0.0_f64.to_bits());
}

#[test]
fn 빈_시리즈와_기준일_없음을_구분한다() {
    let mut r = request(&[]);
    assert_eq!(first(&r)["reason"], "no-bars");
    r["bars"]["XLK"] = bars(&[1.]);
    assert_eq!(first(&r)["reason"], "date-missing");
}

#[test]
fn 선도_문턱이지만_평균_아래면_약화이다() {
    assert_eq!(
        first(&request(&[100., 110., 140., 125.]))["state"],
        "weakening"
    );
}

#[test]
fn 참여도는_최소_세명과_절반_충족을_요구한다() {
    let mut r = bundle_req();
    r["groups"] = json!([{"name":"둘","symbols":["A","B"]}]);
    let out = run(&r).unwrap();
    assert_eq!(out["groups"][0]["state"], "insufficient");
    assert!(out["summary"]["breadth"].is_null());
    assert!(out["summary"]["spread"].is_null());
    r["groups"] = json!([{"name":"일곱","symbols":["A","B","C","D","E","F","G"]}]);
    r["bars"]["F"] = json!([]);
    r["bars"]["G"] = json!([]);
    assert!(run(&r).unwrap()["groups"][0]["breadth"].is_null());
}

#[test]
fn 과거_참여도는_각_시리즈의_인덱스를_쓴다() {
    let mut r = bundle_req();
    r["groups"] = json!([{"name":"합성","symbols":["A","B","C"]}]);
    // 서로 달력이 달라도 각 구성원의 직전 봉을 기준으로 계산한다.
    r["bars"]["B"] = bars(&[1., 2., 3., 4., 5.]);
    r["bars"]["B"].as_array_mut().unwrap().remove(1);
    r["bars"]["B"][3]["time"] = json!("2024-01-06");
    r["bars"]["A"][3]["time"] = json!("2024-01-06");
    r["bars"]["C"][3]["time"] = json!("2024-01-06");
    r["asOf"] = json!("2024-01-06");
    assert_eq!(run(&r).unwrap()["summary"]["breadthChange"], 0.0);
    r["config"]["breadthChangeWindow"] = json!(3);
    assert!(run(&r).unwrap()["summary"]["breadthChange"].is_null());
}

#[test]
fn 참여도_변화는_회복과_감소를_표시한다() {
    let mut r = bundle_req();
    r["groups"] = json!([{"name":"합성","symbols":["A","B","C"]}]);
    for s in ["A", "B", "C"] {
        r["bars"][s] = bars(&[3., 2., 1., 2.]);
    }
    assert_eq!(run(&r).unwrap()["summary"]["breadthChange"], 1.0);
    for s in ["A", "B", "C"] {
        r["bars"][s] = bars(&[1., 2., 3., 2.]);
    }
    assert_eq!(run(&r).unwrap()["summary"]["breadthChange"], -1.0);
}

#[test]
fn 그룹순과_확산_분모를_보존한다() {
    let mut r = bundle_req();
    for s in ["F", "G", "H"] {
        r["bars"][s] = bars(&[4., 3., 2., 1.]);
    }
    r["groups"] = json!([
        {"name":"먼저","symbols":["C","B","A"]},
        {"name":"나중","symbols":["H","G","F"]},
        {"name":"부족","symbols":["D","E"]}
    ]);
    let out = run(&r).unwrap();
    assert_eq!(out["groups"][0]["name"], "먼저");
    assert_eq!(out["groups"][1]["name"], "나중");
    assert_eq!(out["summary"]["spread"], 0.5);
    assert_eq!(out["summary"]["groupsEvaluated"], 2);
}

#[test]
fn 잘못된_공통_계약과_누락_구성원을_거절한다() {
    for req in [
        json!([]),
        json!({}),
        json!({"op":"다른값"}),
        json!({"op":"bundle","asOf":"2024-02-30","bars":{}}),
        json!({"op":"bundle","asOf":"2024-01-01","bars":[]}),
    ] {
        assert!(run(&req).is_err());
    }
    let mut r = bundle_req();
    r["groups"] = json!([{"name":"없음","symbols":["ZZZ"]}]);
    assert!(run(&r).unwrap_err().contains("ZZZ"));
    r["groups"] = Value::Null;
    assert!(run(&r).is_err());
    let mut r = request(&[100.; 4]);
    r["bars"].as_object_mut().unwrap().remove("SPY");
    assert!(run(&r).is_err());
}

#[test]
fn 그룹_생략은_전체_심볼_한_그룹이다() {
    let mut r = bundle_req();
    r.as_object_mut().unwrap().remove("groups");
    let out = run(&r).unwrap();
    assert_eq!(out["groups"].as_array().unwrap().len(), 1);
    assert_eq!(out["groups"][0]["members"], 5);
}

#[test]
fn 그룹_생략은_섹터_etf를_구성원에서_제외한다() {
    let mut r = bundle_req();
    r.as_object_mut().unwrap().remove("groups");
    r["bars"]["XLK"] = bars(&[1., 2., 3., 4.]);
    let out = run(&r).unwrap();
    assert_eq!(out["groups"][0]["members"], 5);
    assert!(out["members"]
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m["symbol"] != "XLK"));
    // 섹터 ETF만 남으면 구성원이 없다는 오류다.
    let only = json!({"op":"bundle","asOf":"2024-01-04","sector":"XLK","config":config(),
        "bars":{"XLK":bars(&[1.,2.,3.,4.])}});
    assert!(run(&only).unwrap_err().contains("구성원"));
}

#[test]
fn 짧은_이력_구성원은_짝지은_표본에서_빠진다() {
    let mut r = bundle_req();
    r["groups"] = json!([{"name":"합성","symbols":["A","B","C","E"]}]);
    r["bars"]["E"] = json!([
        {"time":"2024-01-03","open":1,"high":1,"low":1,"close":1,"volume":0},
        {"time":"2024-01-04","open":1,"high":1,"low":1,"close":1,"volume":0}]);
    let out = run(&r).unwrap();
    // 기준일 참여도는 4명을 세지만, 변화는 두 시점을 모두 계산한 3명만 쓴다.
    assert_eq!(out["summary"]["evaluated"], 4);
    assert_eq!(out["summary"]["pairedEvaluated"], 3);
    assert_eq!(out["summary"]["breadth"], 0.5);
    assert_eq!(out["summary"]["breadthChange"], 0.0);
}

#[test]
fn 기본_설정은_계약과_같다() {
    let c = config::Config::parse(None).unwrap();
    assert_eq!(
        [
            c.drawdown_window,
            c.ma_window,
            c.short_window,
            c.mid_window,
            c.long_window,
            c.breadth_window,
            c.breadth_change_window
        ],
        [60, 60, 5, 21, 63, 20, 5]
    );
    assert_eq!(
        [
            c.deep_drawdown,
            c.behind,
            c.improve,
            c.lead,
            c.breadth_min,
            c.spread_min
        ],
        [-0.1, -0.05, 0.02, 0.05, 0.5, 0.5]
    );
}

#[test]
fn 큰_유한_숫자도_계산_오류를_숨기지_않는다() {
    let mut r = request(&[100.; 4]);
    r["bars"]["XLK"] = bars(&[1e-300, 1., 1e300, 1e300]);
    assert!(run(&r).unwrap_err().contains("범위"));
    r["bars"]["XLK"] = bars(&[1e308; 4]);
    assert_eq!(first(&r)["aboveMa"], false);
}

#[test]
fn 섹터와_구성원의_평균_창을_구분한다() {
    let mut r = bundle_req();
    r["config"]["maWindow"] = json!(2500);
    assert_eq!(run(&r).unwrap()["summary"]["evaluated"], 3);
    r["config"]["breadthWindow"] = json!(5);
    let out = run(&r).unwrap();
    assert_eq!(out["summary"]["evaluated"], 0);
    assert_eq!(out["members"][0]["reason"], "window-short");
}

#[test]
fn 참여도_문턱은_반올림_전_값으로_비교한다() {
    let mut r = bundle_req();
    r["config"]["breadthMin"] = json!(0.66668);
    let out = run(&r).unwrap();
    assert_eq!(out["groups"][0]["breadth"], 0.6667);
    assert_eq!(out["summary"]["spread"], 0.0);
}

#[test]
fn 통합_우선순위는_반올림_동점도_원래_값으로_정한다() {
    let mut r = request(&[100., 90., 70., 80.]);
    r["op"] = json!("observe");
    r["sectorSymbols"] = json!(["XLK", "XLF"]);
    r["bars"]["XLF"] = bars(&[100., 90., 70., 80.0001]);
    for s in ["SYN1", "SYN2", "SYN3", "SYN4", "SYN5", "SYN6"] {
        r["bars"][s] = bars(&[1., 2., 3., 4.]);
    }
    let groups = json!([
        {"name":"합성 A","symbols":["SYN1","SYN2","SYN3"]},
        {"name":"합성 B","symbols":["SYN4","SYN5","SYN6"]}
    ]);
    r["bundles"] = json!({"XLK":groups.clone(),"XLF":groups});
    let out = run(&r).unwrap();
    assert_eq!(out["focus"], json!(["XLF", "XLK"]));
    let values = out["sectors"].as_array().unwrap();
    assert_eq!(
        values.iter().find(|v| v["symbol"] == "XLF").unwrap()["relShort"],
        values.iter().find(|v| v["symbol"] == "XLK").unwrap()["relShort"]
    );
    for s in ["SYN1", "SYN2", "SYN3"] {
        r["bars"][s] = bars(&[1., 2., 3., 2.]);
    }
    r["config"]["breadthMin"] = json!(0.0);
    assert_eq!(run(&r).unwrap()["focus"], json!([]));
}

#[test]
fn 통합_관찰의_알_수_없는_묶음과_잘못된_형식을_거절한다() {
    let mut r = request(&[100.; 4]);
    r["op"] = json!("observe");
    r["sectorSymbols"] = json!(["XLK"]);
    r["bundles"] = json!({"QQQ":[]});
    assert!(run(&r).unwrap_err().contains("QQQ"));
    r["bundles"] = json!({"없음":[]});
    assert!(run(&r).is_err());
    r["bundles"] = Value::Null;
    assert!(run(&r).is_err());
    r.as_object_mut().unwrap().remove("bundles");
    assert_eq!(run(&r).unwrap()["focus"], json!([]));
}

#[test]
fn 회복_관찰은_최근_절대_상승을_요구한다() {
    // 시장보다 덜 빠졌더라도 최근 짧은 창이 하락이면 회복 관찰이 아니다.
    let mut r = request(&[100., 40., 40., 35.]);
    r["bars"]["SPY"] = bars(&[100., 100., 100., 60.]);
    let v = first(&r);
    assert_eq!(v["state"], "lagging");
    assert!(v["relShort"].as_f64().unwrap() >= 0.02);
    assert!(v["returnShort"].as_f64().unwrap() < 0.0);
    // 같은 조건에서 최근 짧은 창만 상승으로 바꾸면 회복 관찰이다.
    r["bars"]["XLK"] = bars(&[100., 40., 40., 50.]);
    assert_eq!(first(&r)["state"], "recovering");
    // 최근 절대 변화가 정확히 0인 동점도 회복 관찰이 아니다.
    r["bars"]["SPY"] = bars(&[100., 100., 100., 90.]);
    r["bars"]["XLK"] = bars(&[100., 60., 60., 60.]);
    assert_eq!(first(&r)["state"], "lagging");
    assert_eq!(first(&r)["returnShort"], 0.0);
}

#[test]
fn 회복_우선순위는_그룹_두_개와_확산_문턱을_요구한다() {
    let mut r = observe_bundle_req();
    assert_eq!(run(&r).unwrap()["focus"], json!(["XLK"]));
    // 유효한 그룹이 하나뿐이면 확산을 판단하지 않는다.
    r["bundles"]["XLK"] = json!([{"name":"합성 상승","symbols":["SYN1","SYN2","SYN3"]}]);
    assert_eq!(run(&r).unwrap()["focus"], json!([]));
    // 두 그룹 중 하나만 확산하면 기본 문턱에서는 포함하지만 올리면 제외한다.
    r["bundles"]["XLK"] = json!([
        {"name":"합성 상승","symbols":["SYN1","SYN2","SYN3"]},
        {"name":"합성 하락","symbols":["SYN4","SYN5","SYN6"]}
    ]);
    r["config"]["spreadMin"] = json!(0.75);
    assert_eq!(run(&r).unwrap()["focus"], json!([]));
}

#[test]
fn 관찰_결과에서_구성원을_섹터와_우선순위에서_제외한다() {
    let mut r = observe_bundle_req();
    let out = run(&r).unwrap();
    let symbols: Vec<_> = out["sectors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["symbol"].as_str().unwrap())
        .collect();
    assert_eq!(symbols, vec!["XLK"]);
    assert_eq!(out["focus"], json!(["XLK"]));
    // bundles가 없으면 benchmark를 뺀 모든 심볼을 섹터로 본다.
    r.as_object_mut().unwrap().remove("bundles");
    r["op"] = json!("sectors");
    let all = run(&r).unwrap();
    assert_eq!(all["sectors"].as_array().unwrap().len(), 7);
    assert!(all["sectors"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["symbol"] == "SYN1"));
}

#[test]
fn 섹터를_구성원으로_동시에_쓰는_묶음을_거절한다() {
    let mut r = observe_bundle_req();
    r["sectorSymbols"] = json!(["XLK", "XLF"]);
    r["bars"]["XLF"] = bars(&[100.; 4]);
    // 다른 묶음의 키를 구성원으로 쓰면 섹터와 구성원의 구분이 모호해진다.
    r["bundles"]["XLF"] = json!([{"name":"섹터 포함","symbols":["XLK","SYN1","SYN2"]}]);
    assert!(run(&r).unwrap_err().contains("동시"));
    // 자기 자신을 구성원으로 쓰는 경우도 같은 규칙이다.
    r["bundles"] = json!({"XLK":[{"name":"자기 포함","symbols":["XLK","SYN1","SYN2"]}]});
    assert!(run(&r).unwrap_err().contains("동시"));
}

#[test]
fn 명시_그룹의_섹터_자신과_벤치마크를_거절한다() {
    let mut r = bundle_req();
    r["groups"] = json!([{"name":"자기","symbols":["XLK","A","B"]}]);
    assert!(run(&r).unwrap_err().contains("XLK"));

    let mut r = observe_bundle_req();
    r["bundles"]["XLK"] = json!([{"name":"벤치마크","symbols":["SPY","SYN1","SYN2"]}]);
    assert!(run(&r).unwrap_err().contains("벤치마크"));
}

#[test]
fn 빈_벤치마크_일봉은_관찰을_거절한다() {
    let mut r = request(&[100.; 4]);
    r["bars"]["SPY"] = json!([]);
    assert!(run(&r).unwrap_err().contains("비어"));
    let mut r = observe_bundle_req();
    r["bars"]["SPY"] = json!([]);
    assert!(run(&r).unwrap_err().contains("비어"));
    // 봉 자체는 있지만 기준일 봉만 없으면 섹터별 불충분이다.
    let mut r = request(&[100.; 4]);
    r["bars"]["SPY"] = bars(&[100.; 3]);
    assert_eq!(first(&r)["reason"], "benchmark-date-missing");
}

#[test]
fn 심볼_길이와_허용_문자를_검증한다() {
    for symbol in ["A B", " A", "A ", "A/B", "가나"] {
        let mut r = request(&[100.; 4]);
        r["bars"][symbol] = bars(&[100.; 4]);
        assert!(run(&r).is_err(), "{symbol}");
    }
    let long = "A".repeat(25);
    let mut r = request(&[100.; 4]);
    r["bars"][long.as_str()] = bars(&[100.; 4]);
    assert!(run(&r).is_err());
    let mut r = bundle_req();
    r["groups"] = json!([{"name":"형식","symbols":["A B"]}]);
    assert!(run(&r).unwrap_err().contains("공백"));
    for symbol in ["005930.KS", "^KS11", "BRK.B", "A_B-C"] {
        bars::symbol_check(symbol).unwrap();
    }
}

#[test]
fn 창_순서와_최소_창을_검증한다() {
    let mut r = request(&[100.; 4]);
    r["config"]["shortWindow"] = json!(4);
    r["config"]["midWindow"] = json!(3);
    r["config"]["longWindow"] = json!(2);
    assert!(run(&r).unwrap_err().contains("shortWindow"));
    r["config"] = config();
    r["config"]["drawdownWindow"] = json!(1);
    assert!(run(&r).unwrap_err().contains("drawdownWindow"));
    r["config"] = config();
    r["config"]["maWindow"] = json!(1);
    assert!(run(&r).unwrap_err().contains("maWindow"));
}

#[test]
fn 확산_문턱의_범위를_검증한다() {
    let mut r = request(&[100.; 4]);
    for value in [json!(-0.01), json!(1.01), json!("0.5"), Value::Null] {
        r["config"]["spreadMin"] = value;
        assert!(run(&r).is_err());
    }
    for value in [json!(0), json!(1), json!(0.5)] {
        r["config"]["spreadMin"] = value.clone();
        assert!(run(&r).is_ok(), "{value}");
    }
}

#[test]
fn 빈_구성원_그룹을_거절한다() {
    let mut r = bundle_req();
    r["groups"] = json!([{"name":"빈","symbols":[]}]);
    assert!(run(&r).unwrap_err().contains("비어"));
    let mut r = observe_bundle_req();
    r["bundles"]["XLK"] = json!([{"name":"빈","symbols":[]}]);
    assert!(run(&r).unwrap_err().contains("비어"));
}

#[test]
fn 관찰_목록_밖_봉은_섹터가_아니고_묶음_키로_거절한다() {
    let mut r = observe_req(&[100., 90., 70., 80.]);
    r["bars"]["AAPL"] = bars(&[1., 2., 3., 4.]);
    r["bars"]["SYN1"] = bars(&[1., 2., 3., 4.]);
    r["bars"]["SYN2"] = bars(&[1., 2., 3., 4.]);
    let out = run(&r).unwrap();
    assert_eq!(out["sectors"].as_array().unwrap().len(), 1);
    assert_eq!(out["sectors"][0]["symbol"], "XLK");
    assert!(out["sectors"][0]["bundle"].is_null());
    // 선택 목록 밖 심볼은 섹터가 아니므로 묶음 키로도 쓸 수 없다.
    r["bundles"] = json!({"AAPL":[{"name":"합성","symbols":["SYN1","SYN2"]}]});
    assert!(run(&r).unwrap_err().contains("AAPL"));
    // 선택 목록 밖 종목은 구성원으로는 쓸 수 있다.
    r["bundles"] = json!({"XLK":[{"name":"합성","symbols":["AAPL","SYN1","SYN2"]}]});
    let out = run(&r).unwrap();
    assert!(out["sectors"][0]["bundle"]["members"]
        .as_array()
        .unwrap()
        .iter()
        .any(|member| member["symbol"] == "AAPL"));
}

#[test]
fn 관찰_섹터_목록의_필수와_형식을_검증한다() {
    let mut r = observe_req(&[100.; 4]);
    r.as_object_mut().unwrap().remove("sectorSymbols");
    assert!(run(&r).unwrap_err().contains("sectorSymbols"));
    for value in [
        json!([]),
        json!("XLK"),
        json!(["XLK", 1]),
        json!([null]),
        json!([""]),
        json!([" XLK"]),
        json!(["XLK "]),
    ] {
        r["sectorSymbols"] = value.clone();
        assert!(run(&r).is_err(), "{value}");
    }
    r["sectorSymbols"] = json!(["XLK", "xlk"]);
    assert!(run(&r).unwrap_err().contains("중복"));
    r["sectorSymbols"] = json!(["SPY"]);
    assert!(run(&r).unwrap_err().contains("benchmark"));
    r["sectorSymbols"] = json!(["QQQ"]);
    assert!(run(&r).unwrap_err().contains("QQQ"));
    r["sectorSymbols"] = json!(["xlk"]);
    assert_eq!(run(&r).unwrap()["sectors"][0]["symbol"], "XLK");
}

#[test]
fn 묶음이_없는_다른_선택_섹터는_구성원이_될_수_없다() {
    let mut r = observe_req(&[100.; 4]);
    r["sectorSymbols"] = json!(["XLK", "XLF"]);
    r["bars"]["XLF"] = bars(&[100.; 4]);
    r["bars"]["SYN1"] = bars(&[1., 2., 3., 4.]);
    r["bars"]["SYN2"] = bars(&[1., 2., 3., 4.]);
    r["bundles"] = json!({"XLK":[{"name":"합성","symbols":["XLF","SYN1","SYN2"]}]});
    let err = run(&r).unwrap_err();
    assert!(err.contains("XLF"));
    assert!(err.contains("동시"));
}

#[test]
fn 같은_섹터_업종_이름은_공백과_대소문자를_무시하고_중복을_거절한다() {
    let mut r = bundle_req();
    r["groups"] = json!([
        {"name":" 합성 ","symbols":["A"]},
        {"name":"합성","symbols":["B"]}
    ]);
    assert!(run(&r).unwrap_err().contains("중복"));
    r["groups"] = json!([
        {"name":"SOX","symbols":["A"]},
        {"name":" sox ","symbols":["B"]}
    ]);
    assert!(run(&r).unwrap_err().contains("중복"));
    r["groups"] = json!([{"name":" 합성 ","symbols":["A","B","C"]}]);
    let out = run(&r).unwrap();
    assert_eq!(out["groups"][0]["name"], "합성");

    let mut r = observe_bundle_req();
    r["bundles"]["XLK"] = json!([
        {"name":"합성 상승 ","symbols":["SYN1"]},
        {"name":"합성 상승","symbols":["SYN2"]}
    ]);
    assert!(run(&r).unwrap_err().contains("중복"));
}

#[test]
fn 묶음_구성원_심볼은_대문자로_정규화하고_중복을_거절한다() {
    let mut r = bundle_req();
    r["groups"] = json!([{"name":"합성","symbols":["a","A","B"]}]);
    assert!(run(&r).unwrap_err().contains("중복"));
    r["groups"] = json!([{"name":"합성","symbols":["a","b","c"]}]);
    let out = run(&r).unwrap();
    let symbols: Vec<_> = out["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["symbol"].as_str().unwrap())
        .collect();
    assert_eq!(symbols, vec!["A", "B", "C"]);
    // 소문자 묶음 키와 구성원도 대문자 bars 키를 정상 참조한다.
    let mut r = observe_bundle_req();
    r["bundles"] = json!({"xlk":[{"name":"합성","symbols":["syn1","SYN2","Syn3"]}]});
    let out = run(&r).unwrap();
    let symbols: Vec<_> = out["sectors"][0]["bundle"]["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member["symbol"].as_str().unwrap())
        .collect();
    assert_eq!(symbols, vec!["SYN1", "SYN2", "SYN3"]);
    r["bundles"] = json!({"XLK":[{"name":"합성","symbols":["syn1","SYN1"]}]});
    assert!(run(&r).unwrap_err().contains("중복"));
}

#[test]
fn 일봉_키의_심볼도_정규화하고_대소문자_충돌을_거절한다() {
    let mut r = request(&[100.; 4]);
    let map = r["bars"].as_object_mut().unwrap();
    let sector = map.remove("XLK").unwrap();
    let benchmark = map.remove("SPY").unwrap();
    map.insert("xlk".into(), sector);
    map.insert("spy".into(), benchmark);
    r["benchmark"] = json!("sPy");
    let out = run(&r).unwrap();
    assert_eq!(out["benchmark"], "SPY");
    assert_eq!(out["sectors"].as_array().unwrap().len(), 1);
    assert_eq!(out["sectors"][0]["symbol"], "XLK");

    r["bars"]["XLK"] = bars(&[100.; 4]);
    assert!(run(&r).unwrap_err().contains("bars의 중복"));
}

#[test]
fn 단독_묶음은_선택_benchmark를_제외하고_sector와_같으면_거절한다() {
    let mut r = bundle_req();
    r["benchmark"] = json!("SPY");
    r["bars"]["SPY"] = bars(&[100.; 4]);
    r.as_object_mut().unwrap().remove("groups");
    let out = run(&r).unwrap();
    assert_eq!(out["groups"][0]["members"], 5);
    assert!(out["members"]
        .as_array()
        .unwrap()
        .iter()
        .all(|member| member["symbol"] != "SPY"));
    // 명시 그룹에 알려진 벤치마크가 들어가면 오류다.
    r["groups"] = json!([{"name":"합성","symbols":["SPY","A"]}]);
    assert!(run(&r).unwrap_err().contains("SPY"));
    r["groups"] = json!([{"name":"합성","symbols":["spy","A"]}]);
    assert!(run(&r).unwrap_err().contains("SPY"));
    // 섹터와 벤치마크가 같으면 오류다.
    r["benchmark"] = json!("xlk");
    assert!(run(&r).unwrap_err().contains("같"));
    // 벤치마크 봉 자체는 단독 묶음에 필요하지 않다.
    let mut r = bundle_req();
    r["benchmark"] = json!("QQQ");
    r.as_object_mut().unwrap().remove("groups");
    assert_eq!(run(&r).unwrap()["groups"][0]["members"], 5);
}

#[test]
fn 묶음이_없는_관찰은_bundle_null을_일관되게_남긴다() {
    let mut r = observe_req(&[100., 90., 70., 80.]);
    r["bars"]["XLF"] = bars(&[100., 90., 70., 80.]);
    r["sectorSymbols"] = json!(["XLK", "XLF"]);
    for omit in [true, false] {
        if omit {
            r.as_object_mut().unwrap().remove("bundles");
        } else {
            r["bundles"] = json!({});
        }
        let out = run(&r).unwrap();
        assert_eq!(out["focus"], json!([]));
        for sector in out["sectors"].as_array().unwrap() {
            assert!(sector.as_object().unwrap().contains_key("bundle"));
            assert!(sector["bundle"].is_null());
        }
    }
}

#[test]
fn 묶음_키는_선택_목록의_부분집합이고_대소문자_충돌을_거절한다() {
    let mut r = observe_bundle_req();
    r["bars"]["XLF"] = bars(&[100.; 4]);
    r["sectorSymbols"] = json!(["XLK", "XLF"]);
    r["bundles"] = json!({
        "XLK":[{"name":"합성","symbols":["SYN1","SYN2","SYN3"]}],
        "xlk":[{"name":"합성","symbols":["SYN4","SYN5","SYN6"]}]
    });
    assert!(run(&r).unwrap_err().contains("중복"));
    r["bundles"] = json!({"QQQ":[{"name":"합성","symbols":["SYN1","SYN2","SYN3"]}]});
    assert!(run(&r).unwrap_err().contains("QQQ"));
    r["bundles"] = json!({"xlk":[{"name":"합성","symbols":["SYN1","SYN2","SYN3"]}]});
    let out = run(&r).unwrap();
    let sectors = out["sectors"].as_array().unwrap();
    assert_eq!(sectors.len(), 2);
    let xlk = sectors.iter().find(|v| v["symbol"] == "XLK").unwrap();
    assert_eq!(xlk["bundle"]["members"].as_array().unwrap().len(), 3);
    let xlf = sectors.iter().find(|v| v["symbol"] == "XLF").unwrap();
    assert!(xlf["bundle"].is_null());
    // 서로 다른 섹터의 독립된 묶음 사이에서는 구성원을 재사용한다.
    let groups = json!([{"name":"합성","symbols":["syn1","SYN2","SYN3"]}]);
    r["bundles"] = json!({"XLK":groups.clone(),"XLF":groups});
    let out = run(&r).unwrap();
    assert_eq!(out["sectors"].as_array().unwrap().len(), 2);
    assert!(out["sectors"]
        .as_array()
        .unwrap()
        .iter()
        .all(|sector| sector["bundle"].is_object()));
}

#[test]
fn 빈_그룹_목록은_기존처럼_빈_묶음이다() {
    let mut r = bundle_req();
    r["groups"] = json!([]);
    let out = run(&r).unwrap();
    assert_eq!(out["groups"], json!([]));
    assert_eq!(out["members"], json!([]));
    assert_eq!(out["summary"]["groupsEvaluated"], 0);
    assert!(out["summary"]["breadth"].is_null());
    assert!(out["summary"]["spread"].is_null());

    let mut r = observe_bundle_req();
    r["bundles"]["XLK"] = json!([]);
    let out = run(&r).unwrap();
    assert_eq!(out["sectors"][0]["bundle"]["groups"], json!([]));
    assert!(out["sectors"][0]["bundle"]["summary"]["breadth"].is_null());
}
