<!-- readme 1: written by `crate-package-standard readme generate --write`; change what it is made from, not this file -->
# xccute

Typed shell commands for Rust: builders for the commands people run, argv commands that are validated and previewed before they execute, chains, scripts and signed snapshots, one facade over xccute_contract, xccute_runtime, xccute_commands and xccute_decisions.

| | |
| --- | --- |
| Kind | library |
| Version | 0.3.1 |
| Minimum Rust | 1.89 |
| `no_std` | no |
| Unsafe code | forbidden: `#![forbid(unsafe_code)]` |
| Dependencies | `chrono`, `ed25519-dalek`, `hex`, `serde`, `serde_json`, `sha2`, `toml`, `xccute_commands`, `xccute_contract`, `xccute_decisions`, `xccute_runtime` |
| Categories | command-line-interface, os |
| Documentation | <https://docs.rs/xccute> |

## Use

```toml
[dependencies]
xccute = "0.3.1"
```

## Example

`examples/chain.rs`:

```rust
//! A command built, printed, and two commands run in a chain.

use xccute::{fs::MkdirBuilder, CommandChain, CommandSpec, RawCommand, ShellCommand};

fn main() {
    println!(
        "{}",
        MkdirBuilder::new("target/demo")
            .parents()
            .mode("755")
            .build()
    );

    let chain = CommandChain::new()
        .then(CommandSpec::new("test").args(["a b", "=", "a b"]))
        .then(RawCommand("exit 3".to_string()));
    println!("{:?}", chain.snapshot().steps);

    // it stops at the first step that fails, and says how it ended
    println!("{}", chain.run().unwrap_err());
}
```

`cargo run --example chain` prints:

```text
mkdir -p -m 755 target/demo
["test 'a b' '=' 'a b'", "exit 3"]
[EXEC] test a b = a b
[EXEC] exit 3
Command exited with code: Some(3)
```

## Public items

| Kind | Names |
| --- | --- |
| Modules | 121 |
| Traits | `CommandPreviewPolicy`, `CompositeArgvPart`, `CompositeShellCommand`, `CompositeShellRoot`, `DynStageFactory`, `Holdable`, `OutputExt`, `RootableCompositeSurface`, `RootableSubCommand`, `RuntimeCommand`, `ShellCommand`, `ShellFragment`, `ShellSubCommand`, `StageDecl`, `ValidatedCommand`, `ValidatedCompositeShellCommand`, `XccuteArrangedCommand`, `XccutePolicyMetadata`, `contract::CommandHelp`, `contract::RootableNestedCommand`, `contract::RootableNestedSurface` |
| Structs | 152 |
| Enums | 32 |
| Type aliases | `CommandPolicyResult`, `CommandValidationResult`, `LinkBuilder`, `PresetTemplate`, `RuntimeConnectorResult`, `RuntimeDecisionGuideResult`, `RuntimeExecutionGateResult`, `RuntimeMaterialVerificationResult`, `RuntimeObservationResult`, `RuntimePlanTransitionResult`, `command_chain::ErrorHandler`, `decisions::DecisionContextPackResult`, `decisions::DecisionContextRequestResult`, `decisions::DecisionGuideTemplateResult`, `decisions::DecisionRunbookJournalResult`, `decisions::DecisionRunbookRecordResult`, `decisions::DecisionRunbookTemplateResult` |
| Functions | `command_chain::chain_from_toml`, `contract::shell_word`, `decisions::awk_observation_tool`, `decisions::builtin_observation_tools`, `decisions::find_observation_tool`, `decisions::grep_observation_tool`, `decisions::observation_tool_by_id`, `decisions::pgrep_observation_tool`, `decisions::ps_observation_tool`, `decisions::sed_observation_tool`, `decisions::stat_observation_tool`, `from_config`, `hold::how_long`, `run_line` |
| Constants and statics | `timing::HOLD_RETRY_BACKOFF`, `timing::HOLD_TIMEOUT`, `timing::TIMING` |

## Errors

| Type | Variants |
| --- | --- |
| `CommandPolicyError` | a struct |
| `CommandValidationError` | a struct |
| `CommandApprovalError` | `Validation`, `Policy` |
| `CommandError` | `Io`, `NonZeroExit`, `ExitFailure`, `ExecutionFailed` |
| `CommandExecutionError` | `Validation`, `Io` |
| `ConfigError` | `MissingStage`, `UnknownStage`, `Toml` |
| `RuntimeConnectorError` | `OperationNotInPlan`, `ObservationCallMismatch`, `Transition` |
| `RuntimeDecisionGuideError` | `ObservationPlanDigestMismatch`, `EvidencePlanDigestMismatch`, `MissingRequiredQuestions` |
| `RuntimeExecutionGateError` | `PlanDigestMismatch`, `ManifestDigestMismatch`, `MaterialVerification`, `MaterialContractNotSatisfied` |
| `RuntimeMaterialVerificationError` | `Io` |
| `RuntimeObservationError` | `RequirementOperationMismatch`, `PlanDigestMismatch`, `EvidencePlanDigestMismatch`, `MissingRequiredObservations` |
| `RuntimePlanTransitionError` | `UnknownOperation`, `UnknownJumpTarget` |
| `decisions::DecisionContextPackError` | `EmptyReplaySelection`, `ReplayRangeOutOfBounds`, `SourceRunbookMismatch` |
| `decisions::DecisionContextRequestError` | `NoActiveQuestionsInContextPack`, `EmptyQuestionSelection`, `QuestionNotInContext`, `DuplicateQuestionSelection`, `MinimumObservationCountUnsatisfied` |
| `decisions::DecisionGuideTemplateError` | `MissingRequiredPathQuestions`, `MissingRequiredPathOperations`, `UnexpectedRequiredQuestion` |
| `decisions::DecisionRunbookJournalError` | `EntryIndexMismatch`, `PreviousEntryDigestMismatch`, `DuplicateRecordDigest` |
| `decisions::DecisionRunbookRecordError` | `ExpectedObservationOnlyRunbook`, `ExpectedConnectorExecutionRunbook`, `ObservationOnlyRunbookHasConnectorCall`, `ConnectorExecutionRunbookMissingConnectorCall`, `GuideContextMismatch`, `ObservationPlanContextMismatch`, `AcknowledgedContextMismatch`, `ConnectorCallMismatch`, `AcknowledgedTransitionMismatch`, `ObservationReceiptPlanMismatch`, `ObservationReceiptExecutionMismatch`, `TraceIsEmpty`, `TraceExecutionMismatch`, `TraceObservationMismatch` |
| `decisions::DecisionRunbookTemplateError` | `Guide`, `MissingConnectorForExecution`, `UnexpectedConnectorForObservationOnly`, `StartOperationNotInPlan`, `MaterialContractPlanMismatch`, `MaterialContractManifestMismatch`, `Connector` |

## Guarantees

| Guarantee | Held by |
| --- | --- |
| An argv command in a chain never meets a shell. | `tests/chain_truth.rs::an_argv_command_in_a_chain_never_meets_a_shell` |
| A snapshot verifies until it is changed. | `tests/chain_truth.rs::a_snapshot_verifies_until_it_is_changed` |

## Limitations

- A shell string is joined by spaces and run by `sh -c`: its values are shell syntax.
- No command has a timeout, and a process a command leaves behind is not ended.

## Documents

- [CHANGELOG.md](CHANGELOG.md)
- [GUIDE.md](GUIDE.md): xccute

## License

MIT OR Apache-2.0: [LICENSE-APACHE](LICENSE-APACHE), [LICENSE-MIT](LICENSE-MIT)
