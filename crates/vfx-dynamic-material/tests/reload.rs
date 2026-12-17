use std::rc::Rc;
use vfx_dynamic_material::material::{Material, PreparedMaterial, ReloadState, Revision};

fn prepared<P>(program: P) -> PreparedMaterial<P> {
    PreparedMaterial {
        program,
        required: Default::default(),
        parameters: Default::default(),
    }
}

fn assert_active(material: &Material<u32>, revision: Revision, program: u32) {
    assert_eq!(material.active_revision(), Some(revision));
    assert_eq!(material.active().unwrap().program, program);
}

#[test]
fn late_results_cannot_replace_or_reject_a_newer_program() {
    let mut material = Material::default();
    let slow_success = material.begin_reload();
    let slow_failure = material.begin_reload();
    let latest = material.begin_reload();
    assert!(material.finish_reload(latest, Ok(prepared(3))));

    assert!(!material.finish_reload(slow_success, Ok(prepared(1))));
    assert!(!material.finish_reload(slow_failure, Err("stale error".into())));
    assert_active(&material, latest, 3);
    assert_eq!(material.reload_state(), &ReloadState::Idle);
}

#[test]
fn stale_success_after_failure_preserves_the_fallback_and_diagnostic() {
    let mut material = Material::default();
    let original = material.begin_reload();
    assert!(material.finish_reload(original, Ok(prepared(1))));
    let stale = material.begin_reload();
    let latest = material.begin_reload();
    assert!(material.finish_reload(latest, Err("bad shader".into())));

    assert!(!material.finish_reload(stale, Ok(prepared(2))));
    assert_active(&material, original, 1);
    assert_eq!(
        material.reload_state(),
        &ReloadState::Failed("bad shader".into())
    );
}

#[test]
fn a_ticket_belongs_only_to_the_material_that_issued_it() {
    let mut a = Material::default();
    let mut b = Material::default();
    let first = a.begin_reload();
    let second = b.begin_reload();
    assert!(!b.finish_reload(first, Ok(prepared(1))));
    assert!(b.active().is_none());
    assert_eq!(b.reload_state(), &ReloadState::Pending(second));
    assert!(a.finish_reload(first, Ok(prepared(1))));
    assert!(b.finish_reload(second, Ok(prepared(2))));
    assert_active(&a, first, 1);
    assert_active(&b, second, 2);
}

#[test]
fn both_success_and_failure_consume_their_ticket() {
    let mut material = Material::default();
    let failed = material.begin_reload();
    assert!(material.finish_reload(failed, Err("invalid".into())));
    assert!(!material.finish_reload(failed, Ok(prepared(1))));
    assert!(material.active_revision().is_none());

    let accepted = material.begin_reload();
    assert!(material.finish_reload(accepted, Ok(prepared(2))));
    assert!(!material.finish_reload(accepted, Ok(prepared(3))));
    assert!(!material.finish_reload(accepted, Err("duplicate".into())));
    assert_active(&material, accepted, 2);
    assert_eq!(material.reload_state(), &ReloadState::Idle);
}

#[test]
fn stale_programs_drop_immediately_but_active_programs_wait_for_replacement() {
    let mut material = Material::default();
    let first = material.begin_reload();
    let program = Rc::new(1);
    let active = Rc::downgrade(&program);
    assert!(material.finish_reload(first, Ok(prepared(program))));

    let stale = material.begin_reload();
    let latest = material.begin_reload();
    let candidate = Rc::new(2);
    let discarded = Rc::downgrade(&candidate);
    assert!(!material.finish_reload(stale, Ok(prepared(candidate))));
    assert!(discarded.upgrade().is_none());
    assert!(active.upgrade().is_some());
    assert_eq!(material.reload_state(), &ReloadState::Pending(latest));

    assert!(material.finish_reload(latest, Ok(prepared(Rc::new(3)))));
    assert!(active.upgrade().is_none());
}
