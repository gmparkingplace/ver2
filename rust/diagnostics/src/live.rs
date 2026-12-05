#[derive(Clone, Debug)]
pub struct CheckOutput {
    pub return_code: i32,
    pub stdout: String,
    pub stderr: String,
}
/// CSV/pandas의 출력 표기를 경계에서 제공한다. 원본은 최신 날짜와 종가를 문자열로 표시한다.
#[derive(Clone, Debug)]
pub struct IndicatorRow {
    pub date: String,
    pub close: String,
    pub signals: [String; 3],
}
pub trait LiveCheckIo {
    fn run(&mut self, command: &[String]) -> Result<CheckOutput, String>;
    fn pine_text(&mut self) -> Result<String, String>;
    fn indicators(&mut self, experiment: &str, file: &str) -> Result<Vec<IndicatorRow>, String>;
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveCheckResult {
    pub stdout: String,
    pub report: Option<String>,
    pub relative_output: String,
    pub exit_code: Option<i32>,
    pub failures: Vec<String>,
    pub error: Option<String>,
}
/// 파일 쓰기·명령 실행·시세 수집을 직접 하지 않는 원본 검증 보고서 조립기.
pub struct LiveCheck {
    pub python: String,
    pub today: String,
}
impl LiveCheck {
    pub fn run(&self, io: &mut dyn LiveCheckIo) -> Result<LiveCheckResult, String> {
        let mut failures = Vec::new();
        let mut log = vec![format!("# 라이브 검증 ({})", self.today)];
        let mut stdout = Vec::new();
        for script in [
            "verify_p2.py",
            "verify_p2b.py",
            "verify_p2c.py",
            "verify_p3.py",
            "verify_p4.py",
            "verify_p5kr.py",
            "verify_exp004.py",
        ] {
            let script = format!("scripts/{script}");
            let output = io.run(&[self.python.clone(), script.clone()])?;
            let ok = output.return_code == 0;
            stdout.push(format!("{} {script}", if ok { "PASS" } else { "FAIL" }));
            if !ok {
                failures.push(script);
                let combined = output.stdout + &output.stderr;
                let tail: String = combined
                    .chars()
                    .skip(combined.chars().count().saturating_sub(1500))
                    .collect();
                log.push(format!("```\n{tail}\n```"));
            }
        }
        let pine = io.pine_text()?;
        let indicators = io.indicators("exp002", "indicators_satl.csv")?;
        for (date, strategy, index, side) in [
            ("2022-09-27", "A", 0, "exit"),
            ("2022-10-04", "A", 0, "entry"),
            ("2022-12-19", "B", 1, "entry"),
            ("2022-10-03", "C", 2, "entry"),
        ] {
            let rows: Vec<_> = indicators
                .iter()
                .filter(|r| r.date.split(' ').next() == Some(date))
                .collect();
            let ok = rows.len() == 1 && rows[0].signals[index] == side && pine.contains(date);
            stdout.push(format!(
                "{} Pine 확인표 {strategy} {side} {date}",
                if ok { "PASS" } else { "FAIL" }
            ));
            if !ok {
                failures.push(format!("pine-{strategy}-{date}"));
            }
        }
        log.push("\n## 최신봉 신호 현황".into());
        for (experiment, symbol, file) in [
            ("exp002", "SATL", "indicators_satl.csv"),
            ("exp004", "005930.KS", "indicators_005930KS.csv"),
            ("exp004", "000660.KS", "indicators_000660KS.csv"),
        ] {
            let rows = io.indicators(experiment, file)?;
            let tail = &rows[rows.len().saturating_sub(5)..];
            let Some(last) = tail.last() else {
                return Ok(LiveCheckResult {
                    stdout: stdout.join("\n") + "\n",
                    report: None,
                    relative_output: format!("results/live_check_{}.md", self.today),
                    exit_code: None,
                    failures,
                    error: Some("IndexError: single positional indexer is out-of-bounds".into()),
                });
            };
            let count = tail
                .iter()
                .filter(|row| row.signals.iter().any(|s| s != "none"))
                .count();
            log.push(format!(
                "- {symbol} {} 종가 {} → A:{} B:{} C:{}",
                last.date, last.close, last.signals[0], last.signals[1], last.signals[2]
            ));
            log.push(format!("  (최근 5봉 중 신호 {count}봉)"));
        }
        log.push("\n- 위 스냅샷이 다음 검증의 포워드 기준. 데이터는 수집 시점(yfinance) 기준이며 실시간이 아니다.".into());
        let representation = format!(
            "[{}]",
            failures
                .iter()
                .map(|s| format!("'{s}'"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        stdout.push(format!(
            "RESULT: {} {representation}",
            if failures.is_empty() {
                "ALL PASS"
            } else {
                "FAIL"
            }
        ));
        Ok(LiveCheckResult {
            stdout: stdout.join("\n") + "\n",
            report: Some(log.join("\n") + "\n"),
            relative_output: format!("results/live_check_{}.md", self.today),
            exit_code: Some(i32::from(!failures.is_empty())),
            failures,
            error: None,
        })
    }
}
