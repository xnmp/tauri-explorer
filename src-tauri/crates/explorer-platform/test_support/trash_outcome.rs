use super::{
    classify_delete, DeleteCompletionEvidence, DeleteItemCompletion, DeleteOutcome, DeletedArtifact,
};

fn evidence(item: DeleteItemCompletion) -> DeleteCompletionEvidence {
    DeleteCompletionEvidence {
        item,
        other_activity: false,
        rejected_transfer_flags: None,
        perform_error: None,
        aborted: Ok(false),
    }
}

#[test]
fn exact_s_ok_with_nonempty_locator_is_recycled() {
    let locator = vec![b':' as u16, b':' as u16, 1];
    assert_eq!(
        classify_delete(evidence(DeleteItemCompletion::One {
            hresult: 0,
            artifact: DeletedArtifact::ParsingName(locator.clone()),
        })),
        DeleteOutcome::Recycled(locator)
    );
}

#[test]
fn exact_dont_process_children_with_nonempty_locator_is_recycled() {
    let locator = vec![b':' as u16, b':' as u16, 1];
    assert_eq!(
        classify_delete(evidence(DeleteItemCompletion::One {
            hresult: 0x0027_0008,
            artifact: DeletedArtifact::ParsingName(locator.clone()),
        })),
        DeleteOutcome::Recycled(locator)
    );
}

#[test]
fn null_created_item_is_known_completion_without_a_recoverable_artifact() {
    assert!(matches!(
        classify_delete(evidence(DeleteItemCompletion::One {
            hresult: 0,
            artifact: DeletedArtifact::Missing,
        })),
        DeleteOutcome::CommittedWithoutArtifact(message)
            if message.contains("did not provide a recoverable Recycle Bin item")
                && message.contains("Undo is unavailable")
    ));
}

#[test]
fn committed_delete_with_unreadable_locator_is_not_retried() {
    assert!(matches!(
        classify_delete(evidence(DeleteItemCompletion::One {
            hresult: 0,
            artifact: DeletedArtifact::Unavailable("bad locator".into()),
        })),
        DeleteOutcome::CommittedWithoutArtifact(message)
            if message.contains("could not be retained") && message.contains("bad locator")
    ));
}

#[test]
fn explicit_user_ignored_status_is_known_unchanged() {
    assert!(matches!(
        classify_delete(evidence(DeleteItemCompletion::One {
            hresult: 0x0027_0005,
            artifact: DeletedArtifact::Missing,
        })),
        DeleteOutcome::Unchanged(message) if message.contains("USER_IGNORED")
    ));
}

#[test]
fn other_nonnegative_status_is_not_generic_success() {
    assert!(matches!(
        classify_delete(evidence(DeleteItemCompletion::One {
            hresult: 0x0027_000B,
            artifact: DeletedArtifact::Missing,
        })),
        DeleteOutcome::Uncertain(message) if message.contains("0x0027000B")
    ));
}

#[test]
fn failed_status_after_perform_is_uncertain() {
    assert!(matches!(
        classify_delete(evidence(DeleteItemCompletion::One {
            hresult: 0x8027_0001u32 as i32,
            artifact: DeletedArtifact::Missing,
        })),
        DeleteOutcome::Uncertain(message) if message.contains("0x80270001")
    ));
}

#[test]
fn empty_locator_cannot_create_recoverable_history() {
    assert!(matches!(
        classify_delete(evidence(DeleteItemCompletion::One {
            hresult: 0,
            artifact: DeletedArtifact::ParsingName(Vec::new()),
        })),
        DeleteOutcome::Uncertain(message) if message.contains("Recycle Bin item")
    ));
}

#[test]
fn contradictory_skipped_status_and_artifact_is_uncertain() {
    assert!(matches!(
        classify_delete(evidence(DeleteItemCompletion::One {
            hresult: 0x0027_0005,
            artifact: DeletedArtifact::ParsingName(vec![1]),
        })),
        DeleteOutcome::Uncertain(message)
            if message.contains("0x00270005") && message.contains("Recycle Bin item")
    ));
}

#[test]
fn missing_duplicate_and_wrong_source_callbacks_are_uncertain() {
    for item in [
        DeleteItemCompletion::Missing,
        DeleteItemCompletion::Duplicate,
        DeleteItemCompletion::InvalidSource("descendant only".into()),
    ] {
        assert!(matches!(
            classify_delete(evidence(item)),
            DeleteOutcome::Uncertain(_)
        ));
    }
}

fn rejected(item: DeleteItemCompletion) -> DeleteCompletionEvidence {
    DeleteCompletionEvidence {
        item,
        other_activity: false,
        rejected_transfer_flags: Some(0x200),
        perform_error: Some("Operation aborted (0x80004004)".into()),
        aborted: Ok(false),
    }
}

fn failed_root(hresult: u32) -> DeleteItemCompletion {
    DeleteItemCompletion::One {
        hresult: hresult as i32,
        artifact: DeletedArtifact::Missing,
    }
}

/// #2276: on a removable drive the Shell offers no recycling, the sink vetoes
/// the item, and the Shell reports that veto as the root's own failure.
#[test]
fn a_vetoed_root_reported_as_failed_has_no_recycle_bin() {
    for item in [
        DeleteItemCompletion::Missing,
        failed_root(0x8000_4004), // E_ABORT, the veto itself
        failed_root(0x8027_0000), // COPYENGINE_E_USER_CANCELLED
    ] {
        assert!(
            matches!(
                classify_delete(rejected(item.clone())),
                DeleteOutcome::NoRecycleBin(_)
            ),
            "{item:?}"
        );
    }
}

#[test]
fn a_veto_with_any_other_activity_stays_uncertain() {
    let with_descendants = DeleteCompletionEvidence {
        other_activity: true,
        ..rejected(failed_root(0x8000_4004))
    };
    let committed = |artifact| DeleteItemCompletion::One {
        hresult: 0,
        artifact,
    };
    for evidence in [
        with_descendants,
        rejected(DeleteItemCompletion::InvalidSource(
            "descendant callback".into(),
        )),
        rejected(DeleteItemCompletion::Duplicate),
        rejected(committed(DeletedArtifact::Missing)),
        rejected(DeleteItemCompletion::One {
            hresult: 0x8000_4004_u32 as i32,
            artifact: DeletedArtifact::ParsingName(vec![1]),
        }),
    ] {
        assert!(matches!(
            classify_delete(evidence),
            DeleteOutcome::Uncertain(message) if message.contains("deletion activity")
        ));
    }
}

#[test]
fn skipped_root_with_descendant_activity_is_uncertain() {
    assert!(matches!(
        classify_delete(DeleteCompletionEvidence {
            item: DeleteItemCompletion::One {
                hresult: 0x0027_0005,
                artifact: DeletedArtifact::Missing,
            },
            other_activity: true,
            rejected_transfer_flags: None,
            perform_error: None,
            aborted: Ok(false),
        }),
        DeleteOutcome::Uncertain(message)
            if message.contains("deletion activity") && message.contains("another Shell item")
    ));
}

#[test]
fn exact_root_artifact_remains_authoritative_for_recursive_directory_activity() {
    let locator = vec![1, 2, 3];
    assert_eq!(
        classify_delete(DeleteCompletionEvidence {
            item: DeleteItemCompletion::One {
                hresult: 0,
                artifact: DeletedArtifact::ParsingName(locator.clone()),
            },
            other_activity: true,
            rejected_transfer_flags: None,
            perform_error: None,
            aborted: Ok(false),
        }),
        DeleteOutcome::Recycled(locator)
    );
}

#[test]
fn exact_item_callback_is_authoritative_over_global_status() {
    let locator = vec![1, 2, 3];
    assert_eq!(
        classify_delete(DeleteCompletionEvidence {
            item: DeleteItemCompletion::One {
                hresult: 0,
                artifact: DeletedArtifact::ParsingName(locator.clone()),
            },
            other_activity: false,
            rejected_transfer_flags: None,
            perform_error: Some("operation-level failure".into()),
            aborted: Ok(true),
        }),
        DeleteOutcome::Recycled(locator)
    );
}
