- W74-19 首次向导旧库保护（第一轮）：`progress\evidence\guide-guard-test.log`（guide_guard 2 passed）；代码 `crates\engine\src\service.rs`。后已补第二 priorUse 信号，见下。

- W74-10 撤销失效归档：`progress\evidence\undo-archive-test.log`（text_review 新增 1 passed）；代码 `crates\engine\src\ops_text.rs` 的 `text_undo` 置 `archives.status=pending`。`WINDOWS-74-MATRIX.csv` W74-10 已记录修复与剩余（归档全文一致/UI）。

- W74-10 补丁后：`progress\evidence\text-review-after.log`（text_review 10 passed）、`progress\evidence\after-w74-10-workspace.log`（183 passed / 34 ignored）。

- S1 数据层（W74-14..17 前置）：`domain-echo-excerpt-tests.log`（4）、`transcript-test-echo.log`（25）、`echo-roundtrip-test.log`（1）、`store-after-migration.log`（2）、`jobs-after-migration.log`（41/1）、`after-s1-workspace.log`（188/34）、`after-s1-frontend.log`（115/14 skipped）。迁移 008/schema 8、稳定 id loader、readingText。

- S2 状态机（W74-14/16/17 部分）：`echo-fixture-after-s2.log`（17）、`text-review-after-s2b.log`（13）、`after-s2-workspace.log`（191/34）。74 开跑清派生字段、echoReviewed 重跑保留、restored 远端保护、恢复清 excerpt/反向 paired、dedupe 重跑写回新列。

- S2 校验补记：`text-review-after-s2c.log`（14）、`after-s2c-workspace.log`（192/34）；`load_segments` 校验无效 excerpt（literal/sourceTime/来源/保护）后清除。

- 67 术语 A2B 码：`text-review-after-a2b.log`（15）、`after-a2b-workspace.log`（193/34）；glossary.rs 支持 D to V / D 2 V → D2V；本场 choices/旧稿自动归一仍待做。

- S3 exclusiveMic（W74-14）：`echo-fixture-after-exclusive2.log`（18）、`after-exclusive-workspace.log`（194/34）、`exclusive-mic-test.log`；清洁回声 true 并隐藏，麦克风叠本地 440Hz 后 false 且不折叠。

- S3b 双轨复核候选（W74-15 部分）：`echo-fixture-after-review-pairs.log`（19）、`after-review-pairs-workspace.log`（195/34）、`review-pairs-test.log`；samePassage/reviewDelay/reviewPairs + `transcript.echoPairs` 只读 API（UI/repeatedSpeech 仍待做）。

- 双轨复核动作/UI（W74-15/17）：`echo-resolve-test.log`、`after-echo-resolve-workspace3.log`（196/34）、`tsc-echo-review2.log`、`frontend-after-echo-review.log`（115/14 skipped）、`frontend-build-echo-review.log`；transcript.echoResolve + EchoReviewDialog + fixture mock。

- W74-19 第二 priorUse / W74-23 视觉提示：`guide-guard-after-summary.log`（3）、`after-vision-message-workspace3.log`（197/34，-j 2）；`rebuild-tests-j2.log` 记录清理后重编译。

- W74-09 本场术语 choice：`text-review-after-local-choice.log`、`local-choice-scope-test.log`、`after-local-choice-workspace.log`（198/34）、`frontend-after-local-choice.log`（115/14 skipped）；迁移 009/schema 9；reject 仅本场，A/B 会议隔离。

- QA 双轨复核空白态（r40，20:10，schema 9）：Inspector 校对“双轨复核…”入口 → 弹窗 → 空态 → 关闭无错误；截图 `fixes/echo-review-dialog.png`；`r40-app.log`；QA exe 485,803,962 B sha256 `8e8d4f42…8edf`；候选行未在 QA 库出现（未实点行内动作）。
