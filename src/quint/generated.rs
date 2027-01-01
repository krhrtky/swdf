use super::*;

pub const SOURCES: &[(&str, &str)] = &[
    ("domain/admission/Admission.qnt", "33823d7845f6d7f171fd843e057575af4c2184fc02ab729261d82ba6478f04d2"),
    ("domain/admission/MCAdmission.cfg", "73e6eee45dd6a93965d83351b403daa15c2ab014aeb549fbd73336043a815d52"),
    ("domain/admission/MCReadiness.cfg", "32e525abfc927b4ace4aea24a4f3a1565c864c72cbe5de77eacab71beee899aa"),
    ("domain/admission/Readiness.qnt", "a9d06fce2095877556beee5f8fda5dcaae8b90de57d78662028c40e18e2a312a"),
    ("domain/application/Application.qnt", "a422533b0e6f518106889a3ca8da0cda2dccf4f83fbaa1c57411712f5786380e"),
    ("domain/application/Dispatch.qnt", "812b934360e128d8c522b95d586de166d015d5e1341811ad8ba11d10926ac8ad"),
    ("domain/application/MCApplication.cfg", "5c6750fc36aeac2fba335e136e908032b1a2514131af2ddcaec7c3eb746fb294"),
    ("domain/application/MCDispatch.cfg", "d9e8d10fedcb11bfeeb7059a5f97c40f0528fec0ac20ab4ef38f3f1f37920a48"),
    ("domain/application/MCDispatch.qnt", "fe432dcb0fd89d96bfe1b4c3e4b2c392a146b422f2a099a58e9300b6830e6c7d"),
    ("domain/application/MCRelease.cfg", "0b6d83092ae81a21fcdacca5e4b2a4aceb8d636450f6f168aaa85e9218002f91"),
    ("domain/application/MCRelease.qnt", "5f811df133a106cdd4452d49b04e616ad13ed616fdb1580777a9c3beed49e242"),
    ("domain/application/Release.qnt", "a7c1cf864eba3815bf3dfca52978839207605acaf40698733ed6f2619247f0a8"),
    ("domain/application/Replay.qnt", "b21549b7bf8d5fdaee09b976adad4b99f246cdf2e620d1582eb82e207bf99b0e"),
    ("domain/autonomy/Autonomy.qnt", "06f7b4f8ca53243bde979093e31247eb01c8f931e229ff16b8750ccf119a6e9e"),
    ("domain/autonomy/Campaign.qnt", "78e76f15a29209348fbc3cfadd51d2310ff44d77239790c195dd638fbf8f1a93"),
    ("domain/autonomy/MCAutonomy.cfg", "1d0107391edf78a44c292a219afa205db0152b71ded692eac174a7dab47012c1"),
    ("domain/factory/Certification.qnt", "5f41fba2b37a6d02e0a4102341373a5d817cdc3c9557ca5538c250607be09bde"),
    ("domain/factory/Factory.qnt", "4a2bb1dc5695e2a1db8cbf465e2a166b5e18c23112d8f9033189bb9e7886a0e6"),
    ("domain/factory/FactorySpots.cfg", "ec7439f213ba9dd3d935a69de4a7850c1f129b7184915206ff828f9768dd723a"),
    ("domain/factory/MCCertification.cfg", "08d145318c317d4994a89f84052cdcfded1285958539282e1ea6b6cd7b53598c"),
    ("domain/factory/MCFactory.cfg", "e52b33f390e15cfd10f46a6d95f323fe6a2e58bf05c1ba017c28fc9bdee02077"),
    ("src/local/IssueWait.model/IssueWait.qnt", "8b199db5cfcb05d960d464029147d2590c1d4ed9550582b30f262467402dcaf3"),
    ("src/local/IssueWait.model/MCIssueWait.cfg", "3306c37591a9b21d1d773bd888cbc1acb5c5b76fd5e13f12cf027cad1e78b0e4"),
    ("src/local/IssueWait.model/MCTransactions.cfg", "6166020a94f30fc1fdefc8bcb23faaaadea701efb4c5b15e4a650977cd723f05"),
    ("src/local/IssueWait.model/Transactions.qnt", "d6cc799644e6b25a8ac3b3711f5170cbb452ca9756193b7f5ac517d286987c55"),
    ("tools/quint/generate.py", "0d6ef039ce16f556cb4622d40f5b826b3c7640361a8941b2670ca8c29b752a08"),
];

macro_rules! admission_definitions {
    () => {
        pub fn workers(&self) -> V { V::op("Set", vec![V::from("a"), V::from("b")]) }
        action!(init, apply_init, "init", |self, paths| {
            for path in &mut *paths { path.state.ticket = V::op("Rec", vec![V::from("phase"), V::from("proposal"), V::from("epoch"), V::from(0), V::from("signature"), V::from("none"), V::from("queued"), V::from(false)]); }
            for path in &mut *paths { path.state.delegation = V::from("free"); }
            for path in &mut *paths { path.state.readers = V::op("Set", vec![]); }
            for path in &mut *paths { path.state.admitted = V::from(0); }
            for path in &mut *paths { path.state.restart_at = V::from("none"); }
            for path in &mut *paths { path.state.now = V::from(0); }
            for path in &mut *paths { path.state.due = V::from(1); }
            for path in &mut *paths { path.state.changed = V::from(false); }
        });
        action!(keep_time, apply_keep_time, "keepTime", |self, paths| {
        });
        action!(keep_work, apply_keep_work, "keepWork", |self, paths| {
        });
        action!(keep_records, apply_keep_records, "keepRecords", |self, paths| {
        });
        pub fn vars(&self) -> V { V::op("Tup", vec![self.ticket.clone(), self.delegation.clone(), self.readers.clone(), self.admitted.clone(), self.restart_at.clone(), self.now.clone(), self.due.clone(), self.changed.clone()]) }
        pub fn valid(&self) -> V { V::from((V::op("ilt", vec![self.now.clone(), V::from(2)])).truth() && (V::from(!(self.changed.clone()).truth())).truth()) }
        pub fn occupied(&self) -> V { V::op("contains", vec![V::op("Set", vec![V::from("reserved"), V::from("adopted"), V::from("ready"), V::from("active"), V::from("pending"), V::from("watch")]), self.delegation.clone()]) }
        pub fn epoch(&self) -> V { if (V::op("contains", vec![V::op("Set", vec![V::from("ready"), V::from("active"), V::from("pending"), V::from("watch"), V::from("done")]), self.delegation.clone()])).truth() { V::from(2) } else { V::from(1) } }
        pub fn waiting(&self) -> V { V::from((V::from((V::from((self.ticket.clone()).field("phase") == V::from("signed"))).truth() && ((self.ticket.clone()).field("queued")).truth())).truth() && (V::from(self.admitted.clone() == V::from(0))).truth()) }
        pub fn active(&self) -> V { V::from((V::op("igt", vec![self.admitted.clone(), V::from(0)])).truth() && (V::from((self.ticket.clone()).field("phase") != V::from("finished"))).truth()) }
        action!(r#move, apply_move, "Move", |self, paths, q_target| {
            for path in &mut *paths { path.state.ticket = V::op("with", vec![self.ticket.clone(), V::from("phase"), q_target.clone()]); }
            self.apply_keep_work(paths);
            if paths.is_empty() { return; }
            self.apply_keep_time(paths);
            if paths.is_empty() { return; }
        });
        action!(request, apply_request, "Request", |self, paths| {
            if !(V::from((self.ticket.clone()).field("phase") == V::from("adopted"))).truth() { paths.clear(); return; }
            if !(self.valid()).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.ticket = V::op("with", vec![V::op("with", vec![self.ticket.clone(), V::from("phase"), V::from("requested")]), V::from("epoch"), self.epoch()]); }
            self.apply_keep_work(paths);
            if paths.is_empty() { return; }
            self.apply_keep_time(paths);
            if paths.is_empty() { return; }
        });
        action!(register, apply_register, "Register", |self, paths, q_s| {
            if !(V::from((self.ticket.clone()).field("phase") == V::from("requested"))).truth() { paths.clear(); return; }
            if !(V::from((self.ticket.clone()).field("epoch") == self.epoch())).truth() { paths.clear(); return; }
            if !(self.valid()).truth() { paths.clear(); return; }
            if !(V::op("contains", vec![V::op("Set", vec![V::from("auto"), V::from("manual")]), q_s.clone()])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.ticket = V::op("with", vec![V::op("with", vec![V::op("with", vec![self.ticket.clone(), V::from("phase"), V::from("signed")]), V::from("signature"), q_s.clone()]), V::from("queued"), V::from(q_s.clone() == V::from("auto"))]); }
            self.apply_keep_work(paths);
            if paths.is_empty() { return; }
            self.apply_keep_time(paths);
            if paths.is_empty() { return; }
        });
        action!(tick, apply_tick, "Tick", |self, paths| {
            if !(V::op("ilt", vec![self.now.clone(), V::from(2)])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.now = V::op("iadd", vec![self.now.clone(), V::from(1)]); }
            self.apply_keep_records(paths);
            if paths.is_empty() { return; }
            self.apply_keep_work(paths);
            if paths.is_empty() { return; }
        });
        action!(invalidate, apply_invalidate, "Invalidate", |self, paths| {
            if !(V::from(!(self.changed.clone()).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.changed = V::from(true); }
            self.apply_keep_records(paths);
            if paths.is_empty() { return; }
            self.apply_keep_work(paths);
            if paths.is_empty() { return; }
        });
        action!(notify, apply_notify, "Notify", |self, paths| {
            if !(V::op("ilt", vec![self.now.clone(), V::from(2)])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.due = if (V::op("ilt", vec![self.now.clone(), self.due.clone()])).truth() { self.now.clone() } else { self.due.clone() }; }
            self.apply_keep_records(paths);
            if paths.is_empty() { return; }
            self.apply_keep_work(paths);
            if paths.is_empty() { return; }
        });
        action!(restart, apply_restart, "Restart", |self, paths| {
            if !(V::from(self.restart_at.clone() == V::from("none"))).truth() { paths.clear(); return; }
            if !((self.ticket.clone()).field("queued")).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.readers = V::op("Set", vec![]); }
            for path in &mut *paths { path.state.restart_at = if (self.waiting()).truth() { V::from("waiting") } else { V::from("later") }; }
            self.apply_keep_records(paths);
            if paths.is_empty() { return; }
            self.apply_keep_time(paths);
            if paths.is_empty() { return; }
        });
        action!(read, apply_read, "Read", |self, paths, q_w| {
            if !(self.waiting()).truth() { paths.clear(); return; }
            if !(self.valid()).truth() { paths.clear(); return; }
            if !(V::op("ilte", vec![self.due.clone(), self.now.clone()])).truth() { paths.clear(); return; }
            if !(V::from(!(self.occupied()).truth())).truth() { paths.clear(); return; }
            if !(V::from(!(V::op("contains", vec![self.readers.clone(), q_w.clone()])).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.readers = V::op("union", vec![self.readers.clone(), V::op("Set", vec![q_w.clone()])]); }
            self.apply_keep_records(paths);
            if paths.is_empty() { return; }
            self.apply_keep_time(paths);
            if paths.is_empty() { return; }
        });
        action!(admit, apply_admit, "Admit", |self, paths, q_w| {
            if !(V::op("contains", vec![self.readers.clone(), q_w.clone()])).truth() { paths.clear(); return; }
            if !(V::from((self.ticket.clone()).field("phase") == V::from("signed"))).truth() { paths.clear(); return; }
            if !(V::from(self.admitted.clone() == V::from(0))).truth() { paths.clear(); return; }
            if !(V::from(!(self.changed.clone()).truth())).truth() { paths.clear(); return; }
            if !(V::op("ilt", vec![self.now.clone(), V::from(2)])).truth() { paths.clear(); return; }
            if !(V::from(!(self.occupied()).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.admitted = V::op("iadd", vec![self.admitted.clone(), V::from(1)]); }
            for path in &mut *paths { path.state.readers = V::op("exclude", vec![self.readers.clone(), V::op("Set", vec![q_w.clone()])]); }
            self.apply_keep_records(paths);
            if paths.is_empty() { return; }
            self.apply_keep_time(paths);
            if paths.is_empty() { return; }
        });
        action!(delegate, apply_delegate, "Delegate", |self, paths, q_target| {
            for path in &mut *paths { path.state.delegation = q_target.clone(); }
            self.apply_keep_work(paths);
            if paths.is_empty() { return; }
            self.apply_keep_time(paths);
            if paths.is_empty() { return; }
        });
        action!(adopt, apply_adopt, "Adopt", |self, paths| {
            if !(V::from((self.ticket.clone()).field("phase") == V::from("proposal"))).truth() { paths.clear(); return; }
            if !(self.valid()).truth() { paths.clear(); return; }
            self.apply_move(paths, V::from("adopted"));
            if paths.is_empty() { return; }
        });
        action!(reject_stale, apply_reject_stale, "RejectStale", |self, paths| {
            if !(V::from((self.ticket.clone()).field("phase") == V::from("requested"))).truth() { paths.clear(); return; }
            if !(V::from((self.ticket.clone()).field("epoch") != self.epoch())).truth() { paths.clear(); return; }
            self.apply_move(paths, V::from("adopted"));
            if paths.is_empty() { return; }
        });
        action!(expire, apply_expire, "Expire", |self, paths| {
            if !(self.waiting()).truth() { paths.clear(); return; }
            if !(V::from(!(self.valid()).truth())).truth() { paths.clear(); return; }
            self.apply_move(paths, V::from("held"));
            if paths.is_empty() { return; }
        });
        action!(finish, apply_finish, "Finish", |self, paths| {
            if !(self.active()).truth() { paths.clear(); return; }
            self.apply_move(paths, V::from("finished"));
            if paths.is_empty() { return; }
        });
        action!(claim, apply_claim, "Claim", |self, paths| {
            if !(V::from(self.delegation.clone() == V::from("free"))).truth() { paths.clear(); return; }
            if !(self.valid()).truth() { paths.clear(); return; }
            if !(V::from(!(self.active()).truth())).truth() { paths.clear(); return; }
            if !(V::from(!(self.waiting()).truth())).truth() { paths.clear(); return; }
            self.apply_delegate(paths, V::from("reserved"));
            if paths.is_empty() { return; }
        });
        action!(adopt_delegated, apply_adopt_delegated, "AdoptDelegated", |self, paths| {
            if !(V::from(self.delegation.clone() == V::from("reserved"))).truth() { paths.clear(); return; }
            if !(self.valid()).truth() { paths.clear(); return; }
            self.apply_delegate(paths, V::from("adopted"));
            if paths.is_empty() { return; }
        });
        action!(sign_delegated, apply_sign_delegated, "SignDelegated", |self, paths| {
            if !(V::from(self.delegation.clone() == V::from("adopted"))).truth() { paths.clear(); return; }
            if !(self.valid()).truth() { paths.clear(); return; }
            self.apply_delegate(paths, V::from("ready"));
            if paths.is_empty() { return; }
        });
        action!(admit_delegated, apply_admit_delegated, "AdmitDelegated", |self, paths| {
            if !(V::from(self.delegation.clone() == V::from("ready"))).truth() { paths.clear(); return; }
            if !(self.valid()).truth() { paths.clear(); return; }
            if !(V::from(!(self.active()).truth())).truth() { paths.clear(); return; }
            self.apply_delegate(paths, V::from("active"));
            if paths.is_empty() { return; }
        });
        action!(send, apply_send, "Send", |self, paths| {
            if !(V::from(self.delegation.clone() == V::from("active"))).truth() { paths.clear(); return; }
            if !(self.valid()).truth() { paths.clear(); return; }
            self.apply_delegate(paths, V::from("pending"));
            if paths.is_empty() { return; }
        });
        action!(reconcile, apply_reconcile, "Reconcile", |self, paths| {
            if !(V::from(self.delegation.clone() == V::from("pending"))).truth() { paths.clear(); return; }
            self.apply_delegate(paths, V::from("watch"));
            if paths.is_empty() { return; }
        });
        action!(observe, apply_observe, "Observe", |self, paths| {
            if !(V::from(self.delegation.clone() == V::from("watch"))).truth() { paths.clear(); return; }
            self.apply_delegate(paths, V::from("done"));
            if paths.is_empty() { return; }
        });
        action!(release, apply_release, "Release", |self, paths| {
            if !(V::from(!(self.valid()).truth())).truth() { paths.clear(); return; }
            if !(V::op("contains", vec![V::op("Set", vec![V::from("reserved"), V::from("adopted"), V::from("ready"), V::from("active")]), self.delegation.clone()])).truth() { paths.clear(); return; }
            self.apply_delegate(paths, if (V::from(self.epoch() == V::from(2))).truth() { V::from("done") } else { V::from("cancelled") });
            if paths.is_empty() { return; }
        });
        action!(work, apply_work, "Work", |self, paths| {
            branch(paths, 0..2, |paths, i| match i {
                0 => { self.apply_expire(paths);
                if paths.is_empty() { return; } },
                1 => { branch(paths, (self.workers()).elements(), |paths, q_w| {
                    branch(paths, 0..2, |paths, i| match i {
                        0 => { self.apply_read(paths, q_w.clone());
                        if paths.is_empty() { return; } },
                        1 => { self.apply_admit(paths, q_w.clone());
                        if paths.is_empty() { return; } },
                        _ => unreachable!(),
                    });
                }); },
                _ => unreachable!(),
            });
        });
        action!(step, apply_step, "step", |self, paths| {
            branch(paths, 0..19, |paths, i| match i {
                0 => { self.apply_adopt(paths);
                if paths.is_empty() { return; } },
                1 => { self.apply_request(paths);
                if paths.is_empty() { return; } },
                2 => { self.apply_reject_stale(paths);
                if paths.is_empty() { return; } },
                3 => { branch(paths, (V::op("Set", vec![V::from("auto"), V::from("manual"), V::from("unsigned"), V::from("wrongOrder")])).elements(), |paths, q_s| {
                    self.apply_register(paths, q_s.clone());
                    if paths.is_empty() { return; }
                }); },
                4 => { self.apply_tick(paths);
                if paths.is_empty() { return; } },
                5 => { self.apply_invalidate(paths);
                if paths.is_empty() { return; } },
                6 => { self.apply_notify(paths);
                if paths.is_empty() { return; } },
                7 => { self.apply_restart(paths);
                if paths.is_empty() { return; } },
                8 => { self.apply_work(paths);
                if paths.is_empty() { return; } },
                9 => { self.apply_finish(paths);
                if paths.is_empty() { return; } },
                10 => { self.apply_claim(paths);
                if paths.is_empty() { return; } },
                11 => { self.apply_adopt_delegated(paths);
                if paths.is_empty() { return; } },
                12 => { self.apply_sign_delegated(paths);
                if paths.is_empty() { return; } },
                13 => { self.apply_admit_delegated(paths);
                if paths.is_empty() { return; } },
                14 => { self.apply_send(paths);
                if paths.is_empty() { return; } },
                15 => { self.apply_reconcile(paths);
                if paths.is_empty() { return; } },
                16 => { self.apply_observe(paths);
                if paths.is_empty() { return; } },
                17 => { self.apply_release(paths);
                if paths.is_empty() { return; } },
                18 => { if !(V::from(self.now.clone() == V::from(2))).truth() { paths.clear(); return; }
                if !(V::from(!(V::from((V::from((self.waiting()).truth() || (self.active()).truth())).truth() || (self.occupied()).truth())).truth())).truth() { paths.clear(); return; }
                self.apply_keep_records(paths);
                if paths.is_empty() { return; }
                self.apply_keep_work(paths);
                if paths.is_empty() { return; }
                self.apply_keep_time(paths);
                if paths.is_empty() { return; } },
                _ => unreachable!(),
            });
        });
    };
}

macro_rules! readiness_definitions {
    () => {
        pub fn draft_defects(&self) -> V { V::op("Set", vec![V::from("missing"), V::from("malformed"), V::from("conflict"), V::from("scope"), V::from("self"), V::from("target"), V::from("base"), V::from("moved"), V::from("expression"), V::from("fixed"), V::from("regression"), V::from("collision"), V::from("held"), V::from("defer"), V::from("escalate"), V::from("decline")]) }
        pub fn stage(&self) -> V { if (V::op("contains", vec![self.ledger.clone(), V::from("approved")])).truth() { V::from("ADMISSION") } else { if (V::op("contains", vec![self.ledger.clone(), V::from("adopted")])).truth() { V::from("APPROVAL") } else { V::from("ADOPTION") } } }
        pub fn may_inspect(&self) -> V { V::from(V::op("intersect", vec![self.facts.clone(), V::op("Set", vec![V::from("missing"), V::from("malformed"), V::from("collision"), V::from("held"), V::from("self"), V::from("scope"), V::from("target"), V::from("base"), V::from("moved"), V::from("unavailable")])]) == V::op("Set", vec![])) }
        pub fn reason(&self, q_f: V) -> V { if (V::from(q_f.clone() == V::from("stop"))).truth() { V::from("QUALIFICATION") } else { if (V::from(q_f.clone() == V::from("pending"))).truth() { V::from("PENDING_OPERATION") } else { if (V::from(q_f.clone() == V::from("expired"))).truth() { V::from("EXPIRED") } else { if (V::from(q_f.clone() == V::from("missing"))).truth() { V::from("ORDER_REQUIRED") } else { if (V::from(q_f.clone() == V::from("malformed"))).truth() { V::from("INVALID_ORDER") } else { if (V::from(q_f.clone() == V::from("collision"))).truth() { V::from("KEY_CONFLICT") } else { if (V::from(q_f.clone() == V::from("held"))).truth() { V::from("HELD") } else { if (V::from(q_f.clone() == V::from("defer"))).truth() { V::from("DEFER") } else { if (V::from(q_f.clone() == V::from("escalate"))).truth() { V::from("ESCALATE") } else { if (V::from(q_f.clone() == V::from("decline"))).truth() { V::from("DECLINE") } else { if (V::from(q_f.clone() == V::from("conflict"))).truth() { V::from("CONTRADICTION") } else { if (V::from(q_f.clone() == V::from("scope"))).truth() { V::from("FILE_NOT_ALLOWED") } else { if (V::from(q_f.clone() == V::from("self"))).truth() { V::from("SELF_MODIFICATION") } else { if (V::from(q_f.clone() == V::from("moved"))).truth() { V::from("BASE_MISMATCH") } else { if (V::from(q_f.clone() == V::from("expression"))).truth() { V::from("PROFILE_MISMATCH") } else { if (V::from(q_f.clone() == V::from("fixed"))).truth() { V::from("NOT_REPRODUCED") } else { if (V::from(q_f.clone() == V::from("regression"))).truth() { V::from("REGRESSION") } else { if (V::from(q_f.clone() == V::from("busy"))).truth() { V::from("BUSY") } else { V::from("EVIDENCE_UNAVAILABLE") } } } } } } } } } } } } } } } } } } }
        pub fn waiting(&self) -> V { V::from((V::op("contains", vec![self.ledger.clone(), V::from("requested")])).truth() && (V::from(!(V::op("contains", vec![self.ledger.clone(), V::from("approved")])).truth())).truth()) }
        pub fn signer(&self) -> V { if (V::from(self.route.clone() == V::from("individual"))).truth() { V::from("maintainer") } else { V::from("authorizer") } }
        pub fn vars(&self) -> V { V::op("Tup", vec![self.route.clone(), self.revision.clone(), self.facts.clone(), self.ledger.clone(), self.viewer.clone(), self.git_read.clone(), self.checked_revision.clone()]) }
        pub fn visible(&self) -> V { V::op("contains", vec![V::op("Set", vec![V::from("requester"), V::from("agent")]), self.viewer.clone()]) }
        pub fn current(&self) -> V { V::from((V::from(self.checked_revision.clone() == self.revision.clone())).truth() && (V::from(self.facts.clone() == V::op("Set", vec![]))).truth()) }
        action!(record, apply_record, "Record", |self, paths, q_items| {
            for path in &mut *paths { path.state.ledger = V::op("union", vec![self.ledger.clone(), q_items.clone()]); }
            for path in &mut *paths { path.state.viewer = V::from("none"); }
            for path in &mut *paths { path.state.git_read = V::from(false); }
            for path in &mut *paths { path.state.checked_revision = V::from(0); }
        });
        action!(change, apply_change, "Change", |self, paths, q_next_facts, q_retained| {
            if !(V::from(self.revision.clone() == V::from(1))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.revision = V::from(2); }
            for path in &mut *paths { path.state.facts = q_next_facts.clone(); }
            for path in &mut *paths { path.state.ledger = q_retained.clone(); }
            for path in &mut *paths { path.state.viewer = V::from("none"); }
            for path in &mut *paths { path.state.git_read = V::from(false); }
        });
        pub fn reasons(&self) -> V { V::op("union", vec![(self.facts.clone()).higher("map", |q_f| self.reason(q_f.clone())), if (self.waiting()).truth() { V::op("Set", vec![V::from("SIGNATURE_PENDING")]) } else { V::op("Set", vec![]) }]) }
        pub fn display_stage(&self) -> V { if (self.visible()).truth() { self.stage() } else { V::from("REDACTED") } }
        pub fn unchecked(&self) -> V { if (V::from((self.visible()).truth() && (V::from(!(self.git_read.clone()).truth())).truth())).truth() { V::op("Set", vec![V::from("BASE_EXPRESSION")]) } else { V::op("Set", vec![]) } }
        action!(adopt, apply_adopt, "Adopt", |self, paths| {
            if !(V::from(self.stage() == V::from("ADOPTION"))).truth() { paths.clear(); return; }
            if !(self.current()).truth() { paths.clear(); return; }
            self.apply_record(paths, if (V::from(self.route.clone() == V::from("delegation"))).truth() { V::op("Set", vec![V::from("reserved"), V::from("adopted")]) } else { V::op("Set", vec![V::from("adopted")]) });
            if paths.is_empty() { return; }
        });
        action!(request, apply_request, "Request", |self, paths| {
            if !(V::from(self.stage() == V::from("APPROVAL"))).truth() { paths.clear(); return; }
            if !(V::from(!(self.waiting()).truth())).truth() { paths.clear(); return; }
            if !(self.current()).truth() { paths.clear(); return; }
            self.apply_record(paths, V::op("Set", vec![V::from("requested")]));
            if paths.is_empty() { return; }
        });
        action!(approve, apply_approve, "Approve", |self, paths| {
            if !(self.waiting()).truth() { paths.clear(); return; }
            if !(V::from(self.facts.clone() == V::op("Set", vec![]))).truth() { paths.clear(); return; }
            self.apply_record(paths, V::op("Set", vec![V::from("approved")]));
            if paths.is_empty() { return; }
        });
        action!(revise, apply_revise, "Revise", |self, paths| {
            if !(V::from(self.stage() == V::from("ADOPTION"))).truth() { paths.clear(); return; }
            self.apply_change(paths, V::op("Set", vec![]), V::op("Set", vec![]));
            if paths.is_empty() { return; }
        });
        action!(reproduction_failed, apply_reproduction_failed, "ReproductionFailed", |self, paths| {
            branch(paths, (V::op("Set", vec![V::from("fixed"), V::from("regression")])).elements(), |paths, q_finding| {
                if !(V::from(self.route.clone() == V::from("individual"))).truth() { paths.clear(); return; }
                if !(V::from(self.stage() == V::from("APPROVAL"))).truth() { paths.clear(); return; }
                if !(V::from(!(self.waiting()).truth())).truth() { paths.clear(); return; }
                self.apply_change(paths, V::op("Set", vec![q_finding.clone()]), self.ledger.clone());
                if paths.is_empty() { return; }
            });
        });
        action!(init, apply_init, "init", |self, paths| {
            branch(paths, (V::op("Set", vec![V::from("individual"), V::from("delegation")])).elements(), |paths, q_source| {
                branch(paths, (V::op("union", vec![(self.draft_defects()).higher("map", |q_d| V::op("Set", vec![q_d.clone()])), V::op("Set", vec![V::op("Set", vec![])])])).elements(), |paths, q_defects| {
                    paths.retain(|_row| (V::from((V::from(q_source.clone() == V::from("delegation"))).truth() || (V::from(V::op("intersect", vec![q_defects.clone(), V::op("Set", vec![V::from("fixed"), V::from("regression")])]) == V::op("Set", vec![]))).truth())).truth());
                    for path in &mut *paths { path.state.route = q_source.clone(); }
                    for path in &mut *paths { path.state.revision = V::from(1); }
                    for path in &mut *paths { path.state.facts = q_defects.clone(); }
                    for path in &mut *paths { path.state.ledger = V::op("Set", vec![]); }
                    for path in &mut *paths { path.state.viewer = V::from("none"); }
                    for path in &mut *paths { path.state.git_read = V::from(false); }
                    for path in &mut *paths { path.state.checked_revision = V::from(0); }
                });
            });
        });
        pub fn decision(&self) -> V { if (V::op("contains", vec![self.reasons(), V::from("QUALIFICATION")])).truth() { V::op("Tup", vec![V::from("BLOCKED"), V::from("STOP"), V::from("maintainer"), V::from("REQUALIFIED")]) } else { if (V::op("contains", vec![self.reasons(), V::from("PENDING_OPERATION")])).truth() { V::op("Tup", vec![V::from("WAIT"), V::from("RECONCILE"), V::from("host"), V::from("POLL")]) } else { if (V::op("contains", vec![self.reasons(), V::from("EXPIRED")])).truth() { V::op("Tup", vec![V::from("BLOCKED"), V::from("RENEW"), V::from("maintainer"), V::from("NEW_VERSION")]) } else { if (V::op("contains", vec![self.reasons(), V::from("EVIDENCE_UNAVAILABLE")])).truth() { V::op("Tup", vec![V::from("UNKNOWN"), V::from("FETCH"), V::from("host"), V::from("REFRESH")]) } else { if (V::op("contains", vec![self.reasons(), V::from("ORDER_REQUIRED")])).truth() { V::op("Tup", vec![V::from("BLOCKED"), V::from("ADD_ORDER"), V::from("requester"), V::from("ORDER_ADDED")]) } else { if (V::op("contains", vec![self.reasons(), V::from("INVALID_ORDER")])).truth() { V::op("Tup", vec![V::from("BLOCKED"), V::from("REVISE_ORDER"), V::from("requester"), V::from("ORDER_REVISED")]) } else { if (V::op("contains", vec![self.reasons(), V::from("KEY_CONFLICT")])).truth() { V::op("Tup", vec![V::from("BLOCKED"), V::from("CHECK_EXISTING"), V::from("requester"), V::from("NEW_VERSION")]) } else { if (V::op("contains", vec![self.reasons(), V::from("HELD")])).truth() { V::op("Tup", vec![V::from("CLOSED"), V::from("REVIEW_PREVIOUS"), V::from("maintainer"), V::from("NEW_VERSION")]) } else { if (V::op("contains", vec![self.reasons(), V::from("DEFER")])).truth() { V::op("Tup", vec![V::from("BLOCKED"), V::from("ADD_EVIDENCE"), V::from("requester"), V::from("NEW_EVIDENCE")]) } else { if (V::op("contains", vec![self.reasons(), V::from("ESCALATE")])).truth() { V::op("Tup", vec![V::from("BLOCKED"), V::from("DECIDE_CONFLICT"), V::from("maintainer"), V::from("NEW_VERSION")]) } else { if (V::op("contains", vec![self.reasons(), V::from("DECLINE")])).truth() { V::op("Tup", vec![V::from("CLOSED"), V::from("DECLINE"), V::from("maintainer"), V::from("NEW_EVIDENCE")]) } else { if (V::op("contains", vec![self.reasons(), V::from("CONTRADICTION")])).truth() { V::op("Tup", vec![V::from("BLOCKED"), V::from("REVISE_AC"), V::from("requester"), V::from("ORDER_REVISED")]) } else { if (V::op("contains", vec![self.reasons(), V::from("FILE_NOT_ALLOWED")])).truth() { V::op("Tup", vec![V::from("BLOCKED"), V::from("REVISE_SCOPE"), V::from("requester"), V::from("ORDER_REVISED")]) } else { if (V::op("contains", vec![self.reasons(), V::from("SELF_MODIFICATION")])).truth() { V::op("Tup", vec![V::from("CLOSED"), V::from("MAINTENANCE_PR"), V::from("maintainer"), V::from("NONE")]) } else { if (V::op("contains", vec![self.reasons(), V::from("BASE_MISMATCH")])).truth() { V::op("Tup", vec![V::from("BLOCKED"), V::from("REBASE"), V::from("requester"), V::from("ORDER_REVISED")]) } else { if (V::op("contains", vec![self.reasons(), V::from("PROFILE_MISMATCH")])).truth() { V::op("Tup", vec![V::from("BLOCKED"), V::from("REVIEW_PROFILE"), V::from("maintainer"), V::from("REQUALIFIED")]) } else { if (V::op("contains", vec![self.reasons(), V::from("NOT_REPRODUCED")])).truth() { if (V::from(self.route.clone() == V::from("individual"))).truth() { V::op("Tup", vec![V::from("BLOCKED"), V::from("REVIEW_EXAMPLE"), V::from("requester"), V::from("NEW_EVIDENCE")]) } else { V::op("Tup", vec![V::from("CLOSED"), V::from("DECLINE"), V::from("host"), V::from("NEW_EVIDENCE")]) } } else { if (V::op("contains", vec![self.reasons(), V::from("REGRESSION")])).truth() { V::op("Tup", vec![V::from("BLOCKED"), V::from("DEFER"), V::from("maintainer"), V::from("NEW_EVIDENCE")]) } else { if (V::op("contains", vec![self.reasons(), V::from("BUSY")])).truth() { V::op("Tup", vec![V::from("WAIT"), V::from("WAIT_FOR_SLOT"), V::from("host"), V::from("RELEASE")]) } else { if (V::op("contains", vec![self.reasons(), V::from("SIGNATURE_PENDING")])).truth() { V::op("Tup", vec![V::from("WAIT"), V::from("REVIEW"), self.signer(), V::from("SIGNATURE")]) } else { if (V::from(self.stage() == V::from("ADOPTION"))).truth() { V::op("Tup", vec![V::from("READY"), V::from("DECIDE"), self.signer(), V::from("ADOPTED")]) } else { if (V::from(self.stage() == V::from("APPROVAL"))).truth() { V::op("Tup", vec![V::from("READY"), V::from("REQUEST"), V::from("host"), V::from("REQUESTED")]) } else { V::op("Tup", vec![V::from("READY"), V::from("ADMIT"), V::from("host"), V::from("ADMITTED")]) } } } } } } } } } } } } } } } } } } } } } } }
        pub fn evidence(&self) -> V { V::op("union", vec![self.reasons(), V::op("Set", vec![V::from("PRIVATE_CASE"), V::from("SIGNATURE"), V::from("ORIGINAL")])]) }
        pub fn status(&self) -> V { if (self.visible()).truth() { V::op("item", vec![self.decision(), V::from(1)]) } else { V::from("REDACTED") } }
        pub fn next_action(&self) -> V { if (self.visible()).truth() { V::op("Tup", vec![V::op("item", vec![self.decision(), V::from(2)]), V::op("item", vec![self.decision(), V::from(3)]), V::op("item", vec![self.decision(), V::from(4)])]) } else { V::op("Tup", vec![V::from(""), V::from(""), V::from("")]) } }
        pub fn diagnostics(&self) -> V { if (self.visible()).truth() { V::op("intersect", vec![self.evidence(), self.reasons()]) } else { V::op("Set", vec![]) } }
        action!(diagnose, apply_diagnose, "Diagnose", |self, paths, q_audience| {
            for path in &mut *paths { path.state.viewer = q_audience.clone(); }
            for path in &mut *paths { path.state.git_read = V::from((V::from(q_audience.clone() != V::from("denied"))).truth() && (self.may_inspect()).truth()); }
            for path in &mut *paths { path.state.checked_revision = if (V::from((V::from(q_audience.clone() != V::from("denied"))).truth() && (V::from(V::op("item", vec![self.decision(), V::from(1)]) == V::from("READY"))).truth())).truth() { self.revision.clone() } else { V::from(0) }; }
        });
        action!(invalidate, apply_invalidate, "Invalidate", |self, paths| {
            let q_options = V::op("union", vec![V::op("Set", vec![V::from("stop"), V::from("pending"), V::from("expired"), V::from("unavailable")]), if (V::from(self.stage() == V::from("ADMISSION"))).truth() { V::op("Set", vec![V::from("busy")]) } else { V::op("Set", vec![]) }]);
            branch(paths, (V::op("powerset", vec![q_options.clone()])).elements(), |paths, q_failed| {
                if !(V::from(self.facts.clone() == V::op("Set", vec![]))).truth() { paths.clear(); return; }
                if !(V::from(q_failed.clone() != V::op("Set", vec![]))).truth() { paths.clear(); return; }
                self.apply_change(paths, q_failed.clone(), self.ledger.clone());
                if paths.is_empty() { return; }
            });
        });
        pub fn next_at(&self, q_schedule: V) -> V { if (V::op("contains", vec![V::op("Set", vec![V::from("POLL"), V::from("RELEASE"), V::from("REFRESH")]), V::op("item", vec![self.next_action(), V::from(3)])])).truth() { q_schedule.clone() } else { V::op("Set", vec![]) } }
        pub fn can_request_approval(&self) -> V { V::from((V::from(self.display_stage() == V::from("APPROVAL"))).truth() && (V::from(self.status() == V::from("READY"))).truth()) }
        pub fn can_admit(&self) -> V { V::from((V::from(self.display_stage() == V::from("ADMISSION"))).truth() && (V::from(self.status() == V::from("READY"))).truth()) }
        action!(inspect, apply_inspect, "Inspect", |self, paths| {
            self.apply_diagnose(paths, V::from("requester"));
            if paths.is_empty() { return; }
        });
        action!(step, apply_step, "step", |self, paths| {
            branch(paths, 0..9, |paths, i| match i {
                0 => { self.apply_inspect(paths);
                if paths.is_empty() { return; } },
                1 => { self.apply_diagnose(paths, V::from("denied"));
                if paths.is_empty() { return; } },
                2 => { self.apply_diagnose(paths, V::from("agent"));
                if paths.is_empty() { return; } },
                3 => { self.apply_revise(paths);
                if paths.is_empty() { return; } },
                4 => { self.apply_invalidate(paths);
                if paths.is_empty() { return; } },
                5 => { self.apply_adopt(paths);
                if paths.is_empty() { return; } },
                6 => { self.apply_reproduction_failed(paths);
                if paths.is_empty() { return; } },
                7 => { self.apply_request(paths);
                if paths.is_empty() { return; } },
                8 => { self.apply_approve(paths);
                if paths.is_empty() { return; } },
                _ => unreachable!(),
            });
        });
    };
}

macro_rules! application_definitions {
    () => {
        pub fn empty_candidate(&self) -> V { V::op("Rec", vec![V::from("parent"), V::from(0), V::from("head"), V::from(0), V::from("tree"), V::from(0), V::from("scope"), V::from(false)]) }
        pub fn d(&self) -> V { V::from(1) }
        pub fn b(&self) -> V { V::from(10) }
        pub fn codex_answer(&self, q_a: V, q_t: V) -> V { V::op("Rec", vec![V::from("trial"), q_a.clone(), V::from("authenticated"), V::from(true), V::from("resolved"), V::from(true), V::from("criteria"), V::from(true), V::from("files"), V::from(true), V::from("content"), q_t.clone()]) }
        pub fn p(&self) -> V { V::op("Rec", vec![V::from("orderDigest"), self.d(), V::from("inputs"), V::from(5), V::from("epoch"), V::from(7), V::from("generation"), V::from(3)]) }
        pub fn no_binding(&self) -> V { V::op("Rec", vec![V::from("order"), V::from(0), V::from("policy"), self.p(), V::from("trial"), V::from(0), V::from("head"), V::from(0), V::from("tree"), V::from(0)]) }
        pub fn no_snapshot(&self) -> V { V::op("Rec", vec![V::from("operation"), V::op("iuminus", vec![V::from(1)]), V::from("atStage"), V::from("none"), V::from("policy"), self.p(), V::from("inputs"), V::from(0), V::from("epoch"), V::from(0), V::from("generation"), V::from(0), V::from("healthy"), V::from(false), V::from("authorized"), V::from(false), V::from("actor"), V::from("none"), V::from("budget"), V::from(false), V::from("target"), V::from(0), V::from("base"), V::from(0), V::from("head"), V::from(0), V::from("tree"), V::from(0), V::from("receipt"), V::from(0), V::from("pr"), V::from(0), V::from("app"), V::from(0), V::from("success"), V::from(false), V::from("protected"), V::from(false), V::from("eligible"), V::from(false)]) }
        pub fn original(&self) -> V { V::op("Rec", vec![V::from("order"), self.d(), V::from("base"), self.b(), V::from("policy"), self.p(), V::from("signer"), V::from("maintainer"), V::from("current"), V::from(true)]) }
        pub fn frozen(&self) -> V { V::op("Rec", vec![V::from("parent"), self.b(), V::from("head"), V::op("iadd", vec![V::op("imul", vec![V::from(10), self.attempt.clone()]), (self.answer.clone()).field("content")]), V::from("tree"), (self.answer.clone()).field("content"), V::from("scope"), V::from(true)]) }
        pub fn actor(&self) -> V { if (V::op("ilt", vec![V::op("length", vec![self.confirmed.clone()]), V::from(2)])).truth() { V::from("publisher") } else { if (V::from(V::op("length", vec![self.confirmed.clone()]) == V::from(2))).truth() { V::from("verifier") } else { V::from("merger") } } }
        pub fn empty_evidence(&self) -> V { V::op("Rec", vec![V::from("binding"), self.no_binding(), V::from("issuer"), V::from("none"), V::from("cases"), V::from(false), V::from("positive"), V::from(false), V::from("detected"), V::from(false), V::from("receipt"), V::from(0), V::from("vault"), V::from(0)]) }
        action!(keep_outside, apply_keep_outside, "keepOutside", |self, paths| {
            self.apply_keep_network(paths);
            if paths.is_empty() { return; }
        });
        pub fn replies(&self) -> V { { let q_a = self.codex_answer(self.attempt.clone(), V::from(1)); V::op("Set", vec![q_a.clone(), self.codex_answer(self.attempt.clone(), V::from(2)), V::op("with", vec![q_a.clone(), V::from("trial"), V::op("isub", vec![self.attempt.clone(), V::from(1)])]), V::op("with", vec![q_a.clone(), V::from("authenticated"), V::from(false)]), V::op("with", vec![q_a.clone(), V::from("resolved"), V::from(false)]), V::op("with", vec![q_a.clone(), V::from("criteria"), V::from(false)]), V::op("with", vec![q_a.clone(), V::from("files"), V::from(false)])]) } }
        pub fn e(&self) -> V { V::op("Rec", vec![V::from("order"), self.digest.clone(), V::from("policy"), (self.mandate.clone()).field("policy"), V::from("trial"), self.attempt.clone(), V::from("head"), (self.candidate.clone()).field("head"), V::from("tree"), (self.candidate.clone()).field("tree")]) }
        pub fn requests(&self) -> V { V::op("Set", vec![self.original(), V::op("with", vec![self.original(), V::from("order"), V::from(2)]), V::op("with", vec![self.original(), V::from("base"), V::from(11)]), V::op("with", vec![self.original(), V::from("policy"), V::op("with", vec![self.p(), V::from("orderDigest"), V::from(2)])]), V::op("with", vec![self.original(), V::from("policy"), V::op("with", vec![self.p(), V::from("inputs"), V::from(6)])]), V::op("with", vec![self.original(), V::from("policy"), V::op("with", vec![self.p(), V::from("epoch"), V::from(8)])]), V::op("with", vec![self.original(), V::from("signer"), V::from("codex")]), V::op("with", vec![self.original(), V::from("current"), V::from(false)])]) }
        pub fn work(&self) -> V { V::op("Tup", vec![self.mandate.clone(), self.launches.clone(), self.buffer.clone(), self.answer.clone(), self.candidate.clone(), self.evidence.clone(), self.failed_trees.clone()]) }
        action!(init, apply_init, "init", |self, paths| {
            self.apply_release_init(paths);
            if paths.is_empty() { return; }
            for path in &mut *paths { path.state.mandate = V::op("with", vec![self.original(), V::from("current"), V::from(false)]); }
            for path in &mut *paths { path.state.launches = V::op("List", vec![]); }
            for path in &mut *paths { path.state.buffer = V::from(0); }
            for path in &mut *paths { path.state.answer = self.codex_answer(V::from(0), V::from(0)); }
            for path in &mut *paths { path.state.candidate = self.empty_candidate(); }
            for path in &mut *paths { path.state.evidence = self.empty_evidence(); }
            for path in &mut *paths { path.state.failed_trees = V::op("Set", vec![]); }
            for path in &mut *paths { path.state.snapshot = self.no_snapshot(); }
        });
        action!(keep_trial, apply_keep_trial, "keepTrial", |self, paths| {
        });
        action!(reserve, apply_reserve, "Reserve", |self, paths| {
            self.apply_start(paths);
            if paths.is_empty() { return; }
            self.apply_keep_outside(paths);
            if paths.is_empty() { return; }
            for path in &mut *paths { path.state.buffer = V::from(0); }
            for path in &mut *paths { path.state.answer = self.codex_answer(V::from(0), V::from(0)); }
            for path in &mut *paths { path.state.candidate = self.empty_candidate(); }
            for path in &mut *paths { path.state.evidence = self.empty_evidence(); }
        });
        action!(launch, apply_launch, "Launch", |self, paths, q_actual| {
            if !(V::from(self.phase.clone() == V::from("CHECKING"))).truth() { paths.clear(); return; }
            if !(V::op("ilt", vec![V::op("length", vec![self.launches.clone()]), self.attempt.clone()])).truth() { paths.clear(); return; }
            if (V::from(q_actual.clone() == self.attempt.clone())).truth() {
                self.apply_read(paths);
                if paths.is_empty() { return; }
                for path in &mut *paths { path.state.launches = V::op("append", vec![self.launches.clone(), self.attempt.clone()]); }
            } else {
                self.apply_expire(paths);
                if paths.is_empty() { return; }
            }
            for path in &mut *paths { path.state.buffer = q_actual.clone(); }
            self.apply_keep_outside(paths);
            if paths.is_empty() { return; }
        });
        action!(receive, apply_receive, "Receive", |self, paths, q_r| {
            if !(V::from(self.phase.clone() == V::from("CHECKING"))).truth() { paths.clear(); return; }
            if !(V::from(V::op("length", vec![self.launches.clone()]) == self.attempt.clone())).truth() { paths.clear(); return; }
            if !(V::from((self.answer.clone()).field("content") == V::from(0))).truth() { paths.clear(); return; }
            if (V::from((V::from((V::from((V::from((V::from((q_r.clone()).field("trial") == self.attempt.clone())).truth() && ((q_r.clone()).field("authenticated")).truth())).truth() && ((q_r.clone()).field("resolved")).truth())).truth() && ((q_r.clone()).field("criteria")).truth())).truth() && ((q_r.clone()).field("files")).truth())).truth() {
                self.apply_read(paths);
                if paths.is_empty() { return; }
            } else {
                self.apply_decide(paths, self.attempt.clone(), V::from("UNKNOWN"), V::from(false));
                if paths.is_empty() { return; }
            }
            for path in &mut *paths { path.state.answer = q_r.clone(); }
            self.apply_keep_outside(paths);
            if paths.is_empty() { return; }
        });
        action!(freeze, apply_freeze, "Freeze", |self, paths, q_c| {
            if !(V::from(self.phase.clone() == V::from("CHECKING"))).truth() { paths.clear(); return; }
            if !(V::from((self.answer.clone()).field("content") != V::from(0))).truth() { paths.clear(); return; }
            if !(V::from((self.candidate.clone()).field("head") == V::from(0))).truth() { paths.clear(); return; }
            if (V::from((V::from((V::from((q_c.clone()).field("parent") == (self.mandate.clone()).field("base"))).truth() && ((q_c.clone()).field("scope")).truth())).truth() && (V::from((q_c.clone()).field("tree") == (self.answer.clone()).field("content"))).truth())).truth() {
                self.apply_read(paths);
                if paths.is_empty() { return; }
                for path in &mut *paths { path.state.candidate = q_c.clone(); }
            } else {
                self.apply_decide(paths, self.attempt.clone(), V::from("UNKNOWN"), V::from(false));
                if paths.is_empty() { return; }
                for path in &mut *paths { path.state.candidate = self.empty_candidate(); }
            }
            self.apply_keep_outside(paths);
            if paths.is_empty() { return; }
        });
        action!(verify, apply_verify, "Verify", |self, paths, q_e| {
            if !(V::from(self.phase.clone() == V::from("CHECKING"))).truth() { paths.clear(); return; }
            if !(V::from((self.candidate.clone()).field("head") != V::from(0))).truth() { paths.clear(); return; }
            self.apply_decide(paths, self.attempt.clone(), if ((q_e.clone()).field("detected")).truth() { V::from("PASS") } else { V::from("SURVIVED") }, V::from((V::from((q_e.clone()).field("binding") == self.e())).truth() && (V::from((q_e.clone()).field("issuer") == V::from("verifier"))).truth() && ((q_e.clone()).field("cases")).truth() && ((q_e.clone()).field("positive")).truth() && (V::from((q_e.clone()).field("receipt") == V::op("iadd", vec![V::from(100), (self.candidate.clone()).field("head")]))).truth() && (V::from((q_e.clone()).field("vault") == (q_e.clone()).field("receipt"))).truth()));
            if paths.is_empty() { return; }
            for path in &mut *paths { path.state.evidence = q_e.clone(); }
            for path in &mut *paths { path.state.failed_trees = V::op("Set", vec![]); }
            self.apply_keep_outside(paths);
            if paths.is_empty() { return; }
        });
        action!(violation, apply_violation, "Violation", |self, paths| {
            if !(V::from(self.phase.clone() == V::from("CHECKING"))).truth() { paths.clear(); return; }
            if !(V::from((self.candidate.clone()).field("head") != V::from(0))).truth() { paths.clear(); return; }
            self.apply_decide(paths, self.attempt.clone(), if (V::op("contains", vec![self.failed_trees.clone(), (self.candidate.clone()).field("tree")])).truth() { V::from("REPEATED") } else { V::from("FAIL") }, V::from(true));
            if paths.is_empty() { return; }
            for path in &mut *paths { path.state.failed_trees = V::op("union", vec![self.failed_trees.clone(), V::op("Set", vec![(self.candidate.clone()).field("tree")])]); }
            self.apply_keep_outside(paths);
            if paths.is_empty() { return; }
        });
        pub fn state(&self) -> V { V::op("Tup", vec![self.all_vars(), self.work(), self.snapshot.clone()]) }
        action!(keep_work, apply_keep_work, "keepWork", |self, paths| {
            self.apply_keep_trial(paths);
            if paths.is_empty() { return; }
        });
        action!(admit, apply_admit, "Admit", |self, paths, q_m| {
            if !(V::from(self.phase.clone() == V::from("EMPTY"))).truth() { paths.clear(); return; }
            self.apply_submit(paths, V::from(1), self.d(), V::from((V::from((q_m.clone()).field("order") == self.d())).truth() && (V::from((q_m.clone()).field("base") == self.b())).truth() && (V::from((q_m.clone()).field("policy") == self.p())).truth() && (V::from((q_m.clone()).field("signer") == V::from("maintainer"))).truth() && ((q_m.clone()).field("current")).truth()));
            if paths.is_empty() { return; }
            for path in &mut *paths { path.state.mandate = q_m.clone(); }
            self.apply_keep_trial(paths);
            if paths.is_empty() { return; }
            self.apply_keep_network(paths);
            if paths.is_empty() { return; }
        });
        pub fn reports_for_candidate(&self) -> V { { let q_good = V::op("Rec", vec![V::from("binding"), self.e(), V::from("issuer"), V::from("verifier"), V::from("cases"), V::from(true), V::from("positive"), V::from(true), V::from("detected"), V::from(true), V::from("receipt"), V::op("iadd", vec![V::from(100), (self.candidate.clone()).field("head")]), V::from("vault"), V::op("iadd", vec![V::from(100), (self.candidate.clone()).field("head")])]); V::op("Set", vec![q_good.clone(), V::op("with", vec![q_good.clone(), V::from("issuer"), V::from("codex")]), V::op("with", vec![q_good.clone(), V::from("cases"), V::from(false)]), V::op("with", vec![q_good.clone(), V::from("positive"), V::from(false)]), V::op("with", vec![q_good.clone(), V::from("detected"), V::from(false)]), V::op("with", vec![q_good.clone(), V::from("receipt"), V::from(0)]), V::op("with", vec![q_good.clone(), V::from("vault"), V::from(0)]), V::op("with", vec![V::op("with", vec![q_good.clone(), V::from("receipt"), V::from(0)]), V::from("vault"), V::from(0)]), V::op("with", vec![q_good.clone(), V::from("binding"), V::op("with", vec![self.e(), V::from("order"), V::from(2)])]), V::op("with", vec![q_good.clone(), V::from("binding"), V::op("with", vec![self.e(), V::from("policy"), V::op("with", vec![self.p(), V::from("inputs"), V::from(6)])])]), V::op("with", vec![q_good.clone(), V::from("binding"), V::op("with", vec![self.e(), V::from("trial"), V::op("isub", vec![self.attempt.clone(), V::from(1)])])]), V::op("with", vec![q_good.clone(), V::from("binding"), V::op("with", vec![self.e(), V::from("head"), V::from(99)])]), V::op("with", vec![q_good.clone(), V::from("binding"), V::op("with", vec![self.e(), V::from("tree"), V::from(99)])])]) } }
        pub fn views(&self) -> V { { let q_v = V::op("Rec", vec![V::from("operation"), V::op("length", vec![self.confirmed.clone()]), V::from("atStage"), self.stage.clone(), V::from("policy"), self.p(), V::from("inputs"), V::from(5), V::from("epoch"), V::from(7), V::from("generation"), V::from(3), V::from("healthy"), V::from(true), V::from("authorized"), V::from(true), V::from("actor"), self.actor(), V::from("budget"), V::from(true), V::from("target"), V::from(1), V::from("base"), self.b(), V::from("head"), (self.candidate.clone()).field("head"), V::from("tree"), (self.candidate.clone()).field("tree"), V::from("receipt"), (self.evidence.clone()).field("receipt"), V::from("pr"), if (V::op("igte", vec![V::op("length", vec![self.confirmed.clone()]), V::from(2)])).truth() { V::from(17) } else { V::from(0) }, V::from("app"), if (V::from(V::op("length", vec![self.confirmed.clone()]) == V::from(3))).truth() { V::from(42) } else { V::from(0) }, V::from("success"), V::from(V::op("length", vec![self.confirmed.clone()]) == V::from(3)), V::from("protected"), V::from(true), V::from("eligible"), V::from(V::op("length", vec![self.confirmed.clone()]) == V::from(3))]); { let q_common = V::op("Set", vec![q_v.clone(), V::op("with", vec![q_v.clone(), V::from("inputs"), V::from(6)]), V::op("with", vec![q_v.clone(), V::from("epoch"), V::from(8)]), V::op("with", vec![q_v.clone(), V::from("generation"), V::from(4)]), V::op("with", vec![q_v.clone(), V::from("operation"), V::op("isub", vec![V::op("length", vec![self.confirmed.clone()]), V::from(1)])]), V::op("with", vec![q_v.clone(), V::from("atStage"), V::from("previous")]), V::op("with", vec![q_v.clone(), V::from("policy"), V::op("with", vec![self.p(), V::from("inputs"), V::from(6)])]), V::op("with", vec![q_v.clone(), V::from("target"), V::from(2)]), V::op("with", vec![q_v.clone(), V::from("actor"), V::from("codex")]), V::op("with", vec![q_v.clone(), V::from("healthy"), V::from(false)]), V::op("with", vec![q_v.clone(), V::from("authorized"), V::from(false)]), V::op("with", vec![q_v.clone(), V::from("budget"), V::from(false)]), V::op("with", vec![q_v.clone(), V::from("base"), V::from(11)]), V::op("with", vec![q_v.clone(), V::from("head"), V::from(99)]), V::op("with", vec![q_v.clone(), V::from("tree"), V::from(99)]), V::op("with", vec![q_v.clone(), V::from("receipt"), V::from(0)]), V::op("with", vec![q_v.clone(), V::from("protected"), V::from(false)])]); V::op("union", vec![V::op("union", vec![q_common.clone(), if (V::op("igte", vec![V::op("length", vec![self.confirmed.clone()]), V::from(2)])).truth() { V::op("Set", vec![V::op("with", vec![q_v.clone(), V::from("pr"), V::from(18)])]) } else { V::op("Set", vec![]) }]), if (V::from(V::op("length", vec![self.confirmed.clone()]) == V::from(3))).truth() { V::op("Set", vec![V::op("with", vec![q_v.clone(), V::from("app"), V::from(43)]), V::op("with", vec![q_v.clone(), V::from("success"), V::from(false)]), V::op("with", vec![q_v.clone(), V::from("eligible"), V::from(false)])]) } else { V::op("Set", vec![]) }]) } } }
        action!(recheck, apply_recheck, "Recheck", |self, paths, q_v| {
            let q_ok = V::from((V::from((q_v.clone()).field("operation") == V::op("length", vec![self.confirmed.clone()]))).truth() && (V::from((q_v.clone()).field("atStage") == self.stage.clone())).truth() && (V::from((q_v.clone()).field("policy") == (self.mandate.clone()).field("policy"))).truth() && (V::from((q_v.clone()).field("inputs") == ((self.mandate.clone()).field("policy")).field("inputs"))).truth() && (V::from((q_v.clone()).field("epoch") == ((self.mandate.clone()).field("policy")).field("epoch"))).truth() && (V::from((q_v.clone()).field("generation") == ((self.mandate.clone()).field("policy")).field("generation"))).truth() && ((q_v.clone()).field("healthy")).truth() && ((q_v.clone()).field("authorized")).truth() && ((q_v.clone()).field("budget")).truth() && (V::from((q_v.clone()).field("target") == V::from(1))).truth() && (V::from((q_v.clone()).field("actor") == self.actor())).truth() && (V::from((q_v.clone()).field("base") == (self.mandate.clone()).field("base"))).truth() && (V::from((q_v.clone()).field("head") == (self.candidate.clone()).field("head"))).truth() && (V::from((q_v.clone()).field("tree") == (self.candidate.clone()).field("tree"))).truth() && (V::from((q_v.clone()).field("receipt") == (self.evidence.clone()).field("vault"))).truth() && ((q_v.clone()).field("protected")).truth() && (V::from(!(V::op("igte", vec![V::op("length", vec![self.confirmed.clone()]), V::from(2)])).truth() || (V::from((q_v.clone()).field("pr") == V::from(17))).truth())).truth() && (V::from(!(V::from(V::op("length", vec![self.confirmed.clone()]) == V::from(3))).truth() || (V::from((V::from((V::from((q_v.clone()).field("app") == V::from(42))).truth() && ((q_v.clone()).field("success")).truth())).truth() && ((q_v.clone()).field("eligible")).truth())).truth())).truth());
            if !(V::from(self.phase.clone() == V::from("HANDED_OFF"))).truth() { paths.clear(); return; }
            if !(self.live.clone()).truth() { paths.clear(); return; }
            if !(V::op("contains", vec![V::op("Set", vec![V::from("IDLE"), V::from("PREPARED"), V::from("CLAIMED")]), self.stage.clone()])).truth() { paths.clear(); return; }
            if (q_ok.clone()).truth() {
                branch(paths, 0..3, |paths, i| match i {
                    0 => { self.apply_prepare(paths);
                    if paths.is_empty() { return; } },
                    1 => { self.apply_claim(paths);
                    if paths.is_empty() { return; } },
                    2 => { self.apply_transmit(paths);
                    if paths.is_empty() { return; } },
                    _ => unreachable!(),
                });
            } else {
                self.apply_revoke(paths);
                if paths.is_empty() { return; }
            }
            self.apply_keep_work(paths);
            if paths.is_empty() { return; }
            for path in &mut *paths { path.state.snapshot = q_v.clone(); }
        });
        action!(step, apply_step, "step", |self, paths| {
            branch(paths, 0..13, |paths, i| match i {
                0 => { branch(paths, (self.requests()).elements(), |paths, q_m| {
                    self.apply_admit(paths, q_m.clone());
                    if paths.is_empty() { return; }
                }); },
                1 => { branch(paths, (self.digests()).elements(), |paths, q_d| {
                    if !(V::from(self.phase.clone() != V::from("EMPTY"))).truth() { paths.clear(); return; }
                    self.apply_submit(paths, V::from(1), q_d.clone(), V::from(false));
                    if paths.is_empty() { return; }
                    self.apply_keep_network(paths);
                    if paths.is_empty() { return; }
                    self.apply_keep_work(paths);
                    if paths.is_empty() { return; }
                }); },
                2 => { self.apply_read(paths);
                if paths.is_empty() { return; }
                self.apply_keep_network(paths);
                if paths.is_empty() { return; }
                self.apply_keep_work(paths);
                if paths.is_empty() { return; } },
                3 => { branch(paths, 0..2, |paths, i| match i {
                    0 => { self.apply_reject_base(paths);
                    if paths.is_empty() { return; } },
                    1 => { self.apply_expire(paths);
                    if paths.is_empty() { return; } },
                    _ => unreachable!(),
                });
                self.apply_keep_outside(paths);
                if paths.is_empty() { return; }
                self.apply_keep_trial(paths);
                if paths.is_empty() { return; } },
                4 => { self.apply_reserve(paths);
                if paths.is_empty() { return; } },
                5 => { branch(paths, (V::op("Set", vec![V::from(0), self.attempt.clone()])).elements(), |paths, q_actual| {
                    self.apply_launch(paths, q_actual.clone());
                    if paths.is_empty() { return; }
                }); },
                6 => { branch(paths, (self.replies()).elements(), |paths, q_r| {
                    self.apply_receive(paths, q_r.clone());
                    if paths.is_empty() { return; }
                }); },
                7 => { branch(paths, (V::op("Set", vec![self.frozen(), V::op("with", vec![self.frozen(), V::from("parent"), V::from(11)]), V::op("with", vec![self.frozen(), V::from("scope"), V::from(false)]), V::op("with", vec![self.frozen(), V::from("tree"), V::from(99)])])).elements(), |paths, q_c| {
                    self.apply_freeze(paths, q_c.clone());
                    if paths.is_empty() { return; }
                }); },
                8 => { branch(paths, (self.reports_for_candidate()).elements(), |paths, q_e| {
                    self.apply_verify(paths, q_e.clone());
                    if paths.is_empty() { return; }
                }); },
                9 => { self.apply_violation(paths);
                if paths.is_empty() { return; } },
                10 => { branch(paths, (self.views()).elements(), |paths, q_v| {
                    self.apply_recheck(paths, q_v.clone());
                    if paths.is_empty() { return; }
                }); },
                11 => { branch(paths, 0..7, |paths, i| match i {
                    0 => { self.apply_revoke(paths);
                    if paths.is_empty() { return; } },
                    1 => { self.apply_uncertain(paths);
                    if paths.is_empty() { return; } },
                    2 => { self.apply_resolve(paths);
                    if paths.is_empty() { return; } },
                    3 => { self.apply_record(paths);
                    if paths.is_empty() { return; } },
                    4 => { self.apply_stop(paths);
                    if paths.is_empty() { return; } },
                    5 => { self.apply_detect_conflict(paths);
                    if paths.is_empty() { return; } },
                    6 => { self.apply_fenced(paths);
                    if paths.is_empty() { return; } },
                    _ => unreachable!(),
                });
                self.apply_keep_work(paths);
                if paths.is_empty() { return; } },
                12 => { branch(paths, (self.outcomes()).elements(), |paths, q_outcome| {
                    self.apply_observe(paths, self.attempt.clone(), q_outcome.clone());
                    if paths.is_empty() { return; }
                    self.apply_keep_network(paths);
                    if paths.is_empty() { return; }
                    self.apply_keep_work(paths);
                    if paths.is_empty() { return; }
                }); },
                _ => unreachable!(),
            });
        });
    };
}

macro_rules! dispatch_definitions {
    () => {
        pub fn reports(&self) -> V { V::op("Set", vec![V::from("PASS"), V::from("FAIL"), V::from("UNKNOWN"), V::from("SURVIVED"), V::from("REPEATED")]) }
        pub fn outcomes(&self) -> V { V::op("Set", vec![V::from("OBSERVED"), V::from("UNMET"), V::from("INCONCLUSIVE"), V::from("REVIEW")]) }
        pub fn no_call(&self) -> V { V::op("Rec", vec![V::from("client"), V::from(0), V::from("requested"), V::from(0), V::from("approved"), V::from(false), V::from("reply"), V::from("NONE")]) }
        pub fn no_proof(&self) -> V { V::op("Rec", vec![V::from("version"), V::from(0), V::from("result"), V::from("NONE"), V::from("complete"), V::from(false)]) }
        pub fn no_merge(&self) -> V { V::op("Rec", vec![V::from("version"), V::from(0), V::from("verified"), V::from(false)]) }
        pub fn digests(&self) -> V { V::op("Set", vec![V::from(1), V::from(2)]) }
        action!(dispatch_init, apply_dispatch_init, "DispatchInit", |self, paths| {
            for path in &mut *paths { path.state.phase = V::from("EMPTY"); }
            for path in &mut *paths { path.state.digest = V::from(0); }
            for path in &mut *paths { path.state.attempt = V::from(0); }
            for path in &mut *paths { path.state.proof = self.no_proof(); }
            for path in &mut *paths { path.state.handoffs = V::from(0); }
            for path in &mut *paths { path.state.merge = self.no_merge(); }
            for path in &mut *paths { path.state.observed = V::from(0); }
            for path in &mut *paths { path.state.input = self.no_call(); }
        });
        action!(start, apply_start, "Start", |self, paths| {
            if !(V::from(self.phase.clone() == V::from("READY"))).truth() { paths.clear(); return; }
            if !(V::op("ilt", vec![self.attempt.clone(), V::from(3)])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.phase = V::from("CHECKING"); }
            for path in &mut *paths { path.state.attempt = V::op("iadd", vec![self.attempt.clone(), V::from(1)]); }
            for path in &mut *paths { path.state.proof = self.no_proof(); }
            for path in &mut *paths { path.state.input = self.no_call(); }
        });
        action!(hold, apply_hold, "Hold", |self, paths| {
            for path in &mut *paths { path.state.phase = V::from("HELD"); }
            for path in &mut *paths { path.state.input = self.no_call(); }
        });
        action!(observe, apply_observe, "Observe", |self, paths, q_a, q_outcome| {
            if !(V::op("contains", vec![self.outcomes(), q_outcome.clone()])).truth() { paths.clear(); return; }
            if !(V::from((V::from(self.phase.clone() == V::from("MERGED"))).truth() || (V::from((V::from((V::from(q_a.clone() == self.attempt.clone())).truth() && (V::from(self.phase.clone() == V::from("INCONCLUSIVE"))).truth())).truth() && (V::from(q_outcome.clone() != self.phase.clone())).truth())).truth() || (V::from((V::from((V::from(q_a.clone() == self.attempt.clone())).truth() && (V::op("contains", vec![V::op("Set", vec![V::from("OBSERVED"), V::from("UNMET")]), self.phase.clone()])).truth())).truth() && (V::from(q_outcome.clone() == V::from("REVIEW"))).truth())).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.phase = if (V::from(q_a.clone() == self.attempt.clone())).truth() { q_outcome.clone() } else { self.phase.clone() }; }
            for path in &mut *paths { path.state.observed = if (V::from(q_a.clone() == self.attempt.clone())).truth() { q_a.clone() } else { self.observed.clone() }; }
            for path in &mut *paths { path.state.input = self.no_call(); }
        });
        action!(read, apply_read, "Read", |self, paths| {
        });
        pub fn row(&self) -> V { V::op("Tup", vec![self.phase.clone(), self.digest.clone(), self.attempt.clone(), self.proof.clone(), self.handoffs.clone(), self.merge.clone(), self.observed.clone()]) }
        pub fn visible(&self) -> V { V::op("Tup", vec![self.phase.clone(), self.attempt.clone(), self.handoffs.clone()]) }
        action!(submit, apply_submit, "Submit", |self, paths, q_c, q_d, q_approved| {
            let q_insert = V::from((V::from(self.phase.clone() == V::from("EMPTY"))).truth() && (q_approved.clone()).truth());
            let q_reply = if (V::from(self.phase.clone() == V::from("EMPTY"))).truth() { if (q_approved.clone()).truth() { V::from("NEW") } else { V::from("REFUSED") } } else { if (V::from(q_d.clone() == self.digest.clone())).truth() { V::from("EXISTING") } else { V::from("KEY_CONFLICT") } };
            for path in &mut *paths { path.state.input = V::op("Rec", vec![V::from("client"), q_c.clone(), V::from("requested"), q_d.clone(), V::from("approved"), q_approved.clone(), V::from("reply"), q_reply.clone()]); }
            for path in &mut *paths { path.state.phase = if (q_insert.clone()).truth() { V::from("READY") } else { self.phase.clone() }; }
            for path in &mut *paths { path.state.digest = if (q_insert.clone()).truth() { q_d.clone() } else { self.digest.clone() }; }
        });
        action!(reject_base, apply_reject_base, "RejectBase", |self, paths| {
            if !(V::from(self.phase.clone() == V::from("READY"))).truth() { paths.clear(); return; }
            self.apply_hold(paths);
            if paths.is_empty() { return; }
        });
        action!(expire, apply_expire, "Expire", |self, paths| {
            if !(V::op("contains", vec![V::op("Set", vec![V::from("READY"), V::from("CHECKING")]), self.phase.clone()])).truth() { paths.clear(); return; }
            self.apply_hold(paths);
            if paths.is_empty() { return; }
        });
        action!(decide, apply_decide, "Decide", |self, paths, q_a, q_result, q_complete| {
            let q_decision = if (V::from((V::from(q_a.clone() != self.attempt.clone())).truth() || (V::from(!(q_complete.clone()).truth())).truth())).truth() { V::from("HELD") } else { if (V::from(q_result.clone() == V::from("PASS"))).truth() { V::from("HANDED_OFF") } else { if (V::from((V::from(q_result.clone() == V::from("FAIL"))).truth() && (V::op("ilt", vec![self.attempt.clone(), V::from(3)])).truth())).truth() { V::from("READY") } else { V::from("HELD") } } };
            if !(V::from(self.phase.clone() == V::from("CHECKING"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.proof = V::op("Rec", vec![V::from("version"), q_a.clone(), V::from("result"), q_result.clone(), V::from("complete"), q_complete.clone()]); }
            for path in &mut *paths { path.state.phase = q_decision.clone(); }
            for path in &mut *paths { path.state.handoffs = if (V::from(q_decision.clone() == V::from("HANDED_OFF"))).truth() { V::op("iadd", vec![self.handoffs.clone(), V::from(1)]) } else { self.handoffs.clone() }; }
            for path in &mut *paths { path.state.input = self.no_call(); }
        });
        action!(confirm, apply_confirm, "Confirm", |self, paths, q_a, q_verified| {
            let q_accept = V::from((V::from(q_a.clone() == self.attempt.clone())).truth() && (q_verified.clone()).truth());
            if !(V::from(self.phase.clone() == V::from("HANDED_OFF"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.phase = if (q_accept.clone()).truth() { V::from("MERGED") } else { self.phase.clone() }; }
            for path in &mut *paths { path.state.merge = if (q_accept.clone()).truth() { V::op("Rec", vec![V::from("version"), q_a.clone(), V::from("verified"), q_verified.clone()]) } else { self.merge.clone() }; }
            for path in &mut *paths { path.state.input = self.no_call(); }
        });
        pub fn vars(&self) -> V { V::op("Tup", vec![self.row(), self.input.clone()]) }
        action!(submit_any, apply_submit_any, "SubmitAny", |self, paths| {
            branch(paths, (self.clients()).elements(), |paths, q_c| {
                branch(paths, (self.digests()).elements(), |paths, q_d| {
                    branch(paths, (V::op("Set", vec![V::from(true), V::from(false)])).elements(), |paths, q_ok| {
                        self.apply_submit(paths, q_c.clone(), q_d.clone(), q_ok.clone());
                        if paths.is_empty() { return; }
                    });
                });
            });
        });
        action!(dispatch_next, apply_dispatch_next, "DispatchNext", |self, paths| {
            branch(paths, 0..8, |paths, i| match i {
                0 => { self.apply_submit_any(paths);
                if paths.is_empty() { return; } },
                1 => { self.apply_start(paths);
                if paths.is_empty() { return; } },
                2 => { self.apply_reject_base(paths);
                if paths.is_empty() { return; } },
                3 => { self.apply_expire(paths);
                if paths.is_empty() { return; } },
                4 => { branch(paths, (V::op("to", vec![V::from(1), V::from(3)])).elements(), |paths, q_a| {
                    branch(paths, (self.reports()).elements(), |paths, q_r| {
                        branch(paths, (V::op("Set", vec![V::from(true), V::from(false)])).elements(), |paths, q_full| {
                            self.apply_decide(paths, q_a.clone(), q_r.clone(), q_full.clone());
                            if paths.is_empty() { return; }
                        });
                    });
                }); },
                5 => { branch(paths, (V::op("to", vec![V::from(1), V::from(3)])).elements(), |paths, q_a| {
                    branch(paths, (V::op("Set", vec![V::from(true), V::from(false)])).elements(), |paths, q_ok| {
                        self.apply_confirm(paths, q_a.clone(), q_ok.clone());
                        if paths.is_empty() { return; }
                    });
                }); },
                6 => { branch(paths, (V::op("to", vec![V::from(1), V::from(3)])).elements(), |paths, q_a| {
                    branch(paths, (self.outcomes()).elements(), |paths, q_o| {
                        self.apply_observe(paths, q_a.clone(), q_o.clone());
                        if paths.is_empty() { return; }
                    });
                }); },
                7 => { self.apply_read(paths);
                if paths.is_empty() { return; } },
                _ => unreachable!(),
            });
        });
    };
}

macro_rules! release_definitions {
    () => {
        pub fn ops(&self) -> V { V::op("List", vec![V::from("createRef"), V::from("createPR"), V::from("publishStatus"), V::from("merge")]) }
        pub fn network(&self) -> V { V::op("Tup", vec![self.live.clone(), self.stage.clone(), self.remote.clone(), self.issued.clone(), self.sent.clone(), self.confirmed.clone()]) }
        action!(keep_network, apply_keep_network, "keepNetwork", |self, paths| {
        });
        action!(prepare, apply_prepare, "Prepare", |self, paths| {
            if !(V::from(self.phase.clone() == V::from("HANDED_OFF"))).truth() { paths.clear(); return; }
            if !(self.live.clone()).truth() { paths.clear(); return; }
            if !(V::from(self.stage.clone() == V::from("IDLE"))).truth() { paths.clear(); return; }
            if !(V::op("ilt", vec![V::op("length", vec![self.confirmed.clone()]), V::op("length", vec![self.ops()])])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.stage = V::from("PREPARED"); }
            self.apply_read(paths);
            if paths.is_empty() { return; }
        });
        action!(revoke, apply_revoke, "Revoke", |self, paths| {
            if !(V::op("contains", vec![V::op("union", vec![V::op("Set", vec![V::from("HANDED_OFF"), V::from("MERGED")]), self.outcomes()]), self.phase.clone()])).truth() { paths.clear(); return; }
            if !(self.live.clone()).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.live = V::from(false); }
            self.apply_read(paths);
            if paths.is_empty() { return; }
        });
        action!(claim, apply_claim, "Claim", |self, paths| {
            if !(V::from(self.stage.clone() == V::from("PREPARED"))).truth() { paths.clear(); return; }
            if !(self.live.clone()).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.issued = V::op("append", vec![self.issued.clone(), V::op("nth", vec![self.ops(), V::op("length", vec![self.confirmed.clone()])])]); }
            for path in &mut *paths { path.state.stage = V::from("CLAIMED"); }
            self.apply_read(paths);
            if paths.is_empty() { return; }
        });
        action!(transmit, apply_transmit, "Transmit", |self, paths| {
            if !(V::from(self.stage.clone() == V::from("CLAIMED"))).truth() { paths.clear(); return; }
            if !(self.live.clone()).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.sent = V::op("append", vec![self.sent.clone(), V::op("nth", vec![self.ops(), V::op("length", vec![self.confirmed.clone()])])]); }
            for path in &mut *paths { path.state.stage = V::from("FLIGHT"); }
            for path in &mut *paths { path.state.remote = V::from("PENDING"); }
            self.apply_read(paths);
            if paths.is_empty() { return; }
        });
        action!(uncertain, apply_uncertain, "Uncertain", |self, paths| {
            if !(V::op("contains", vec![V::op("Set", vec![V::from("CLAIMED"), V::from("FLIGHT")]), self.stage.clone()])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.stage = V::from("UNKNOWN"); }
            self.apply_read(paths);
            if paths.is_empty() { return; }
        });
        action!(resolve, apply_resolve, "Resolve", |self, paths| {
            branch(paths, (V::op("Set", vec![V::from("APPLIED"), V::from("DENIED"), V::from("CONFLICT"), V::from("DROPPED")])).elements(), |paths, q_result| {
                if !(V::from(self.remote.clone() == V::from("PENDING"))).truth() { paths.clear(); return; }
                for path in &mut *paths { path.state.remote = q_result.clone(); }
                self.apply_read(paths);
                if paths.is_empty() { return; }
            });
        });
        pub fn all_vars(&self) -> V { V::op("Tup", vec![self.vars(), self.network()]) }
        action!(record, apply_record, "Record", |self, paths| {
            if !(V::op("contains", vec![V::op("Set", vec![V::from("FLIGHT"), V::from("UNKNOWN")]), self.stage.clone()])).truth() { paths.clear(); return; }
            if !(V::from(self.remote.clone() == V::from("APPLIED"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.confirmed = V::op("append", vec![self.confirmed.clone(), V::op("nth", vec![self.ops(), V::op("length", vec![self.confirmed.clone()])])]); }
            if (V::from(V::op("iadd", vec![V::op("length", vec![self.confirmed.clone()]), V::from(1)]) == V::op("length", vec![self.ops()]))).truth() {
                self.apply_confirm(paths, self.attempt.clone(), V::from(true));
                if paths.is_empty() { return; }
            } else {
                self.apply_read(paths);
                if paths.is_empty() { return; }
            }
            for path in &mut *paths { path.state.stage = V::from("IDLE"); }
            for path in &mut *paths { path.state.remote = V::from("NONE"); }
        });
        action!(stop, apply_stop, "Stop", |self, paths| {
            if !(V::op("contains", vec![V::op("Set", vec![V::from("FLIGHT"), V::from("UNKNOWN")]), self.stage.clone()])).truth() { paths.clear(); return; }
            if !(V::op("contains", vec![V::op("Set", vec![V::from("DENIED"), V::from("CONFLICT")]), self.remote.clone()])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.stage = if (V::from(self.remote.clone() == V::from("DENIED"))).truth() { V::from("HELD") } else { V::from("INCIDENT") }; }
            for path in &mut *paths { path.state.live = if (V::from(self.remote.clone() == V::from("CONFLICT"))).truth() { V::from(false) } else { self.live.clone() }; }
            self.apply_read(paths);
            if paths.is_empty() { return; }
        });
        action!(detect_conflict, apply_detect_conflict, "DetectConflict", |self, paths| {
            if !(V::from(self.remote.clone() == V::from("NONE"))).truth() { paths.clear(); return; }
            if !(V::op("contains", vec![V::op("Set", vec![V::from("IDLE"), V::from("PREPARED"), V::from("CLAIMED"), V::from("UNKNOWN")]), self.stage.clone()])).truth() { paths.clear(); return; }
            if (V::from(self.phase.clone() == V::from("HANDED_OFF"))).truth() {
                self.apply_read(paths);
                if paths.is_empty() { return; }
            } else {
                self.apply_expire(paths);
                if paths.is_empty() { return; }
            }
            for path in &mut *paths { path.state.stage = V::from("INCIDENT"); }
            for path in &mut *paths { path.state.live = V::from(false); }
            for path in &mut *paths { path.state.remote = V::from("CONFLICT"); }
        });
        action!(fenced, apply_fenced, "Fenced", |self, paths| {
            if !(V::from(!(self.live.clone()).truth())).truth() { paths.clear(); return; }
            if !(V::from(self.phase.clone() == V::from("HANDED_OFF"))).truth() { paths.clear(); return; }
            if !(V::op("contains", vec![V::op("Set", vec![V::from("IDLE"), V::from("PREPARED")]), self.stage.clone()])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.stage = V::from("HELD"); }
            self.apply_read(paths);
            if paths.is_empty() { return; }
        });
        action!(release_init, apply_release_init, "ReleaseInit", |self, paths| {
            self.apply_dispatch_init(paths);
            if paths.is_empty() { return; }
            for path in &mut *paths { path.state.live = V::from(true); }
            for path in &mut *paths { path.state.stage = V::from("IDLE"); }
            for path in &mut *paths { path.state.remote = V::from("NONE"); }
            for path in &mut *paths { path.state.issued = V::op("List", vec![]); }
            for path in &mut *paths { path.state.sent = V::op("List", vec![]); }
            for path in &mut *paths { path.state.confirmed = V::op("List", vec![]); }
        });
        action!(local, apply_local, "Local", |self, paths| {
            if (V::from(self.phase.clone() == V::from("HANDED_OFF"))).truth() {
                branch(paths, 0..2, |paths, i| match i {
                    0 => { self.apply_read(paths);
                    if paths.is_empty() { return; } },
                    1 => { self.apply_submit_any(paths);
                    if paths.is_empty() { return; } },
                    _ => unreachable!(),
                });
            } else {
                self.apply_dispatch_next(paths);
                if paths.is_empty() { return; }
            }
            self.apply_keep_network(paths);
            if paths.is_empty() { return; }
        });
        action!(release_next, apply_release_next, "ReleaseNext", |self, paths| {
            branch(paths, 0..11, |paths, i| match i {
                0 => { self.apply_local(paths);
                if paths.is_empty() { return; } },
                1 => { self.apply_prepare(paths);
                if paths.is_empty() { return; } },
                2 => { self.apply_revoke(paths);
                if paths.is_empty() { return; } },
                3 => { self.apply_claim(paths);
                if paths.is_empty() { return; } },
                4 => { self.apply_transmit(paths);
                if paths.is_empty() { return; } },
                5 => { self.apply_uncertain(paths);
                if paths.is_empty() { return; } },
                6 => { self.apply_resolve(paths);
                if paths.is_empty() { return; } },
                7 => { self.apply_record(paths);
                if paths.is_empty() { return; } },
                8 => { self.apply_stop(paths);
                if paths.is_empty() { return; } },
                9 => { self.apply_detect_conflict(paths);
                if paths.is_empty() { return; } },
                10 => { self.apply_fenced(paths);
                if paths.is_empty() { return; } },
                _ => unreachable!(),
            });
        });
    };
}

macro_rules! replay_definitions {
    () => {
        pub fn unfinished(&self) -> V { V::op("ilt", vec![self.i.clone(), V::op("length", vec![self.trace()])]) }
        action!(init, apply_init, "init", |self, paths| {
            paths.retain(|_row| (V::op("igt", vec![V::op("length", vec![_row.state.trace()]), V::from(0)])).truth());
            self.apply_dispatch_init(paths);
            if paths.is_empty() { return; }
            for path in &mut *paths { path.state.i = V::from(1); }
            paths.retain(|_row| (V::from(_row.state.visible() == V::op("nth", vec![_row.state.trace(), V::from(0)]))).truth());
        });
        action!(step, apply_step, "step", |self, paths| {
            branch(paths, 0..2, |paths, i| match i {
                0 => { if !(V::op("ilt", vec![self.i.clone(), V::op("length", vec![self.trace()])])).truth() { paths.clear(); return; }
                self.apply_dispatch_next(paths);
                if paths.is_empty() { return; }
                for path in &mut *paths { path.state.i = V::op("iadd", vec![self.i.clone(), V::from(1)]); } },
                1 => { self.apply_read(paths);
                if paths.is_empty() { return; } },
                _ => unreachable!(),
            });
        });
    };
}

macro_rules! autonomy_definitions {
    () => {
        action!(keep_job, apply_keep_job, "keepJob", |self, paths| {
        });
        action!(keep_tracking, apply_keep_tracking, "keepTracking", |self, paths| {
        });
        action!(lookup, apply_lookup, "Lookup", |self, paths, q_count| {
            branch(paths, (V::op("Set", vec![V::from("MERGED"), V::from("HELD"), V::from("UNKNOWN")])).elements(), |paths, q_response| {
                if !(V::from(self.phase.clone() == V::from("UNKNOWN"))).truth() { paths.clear(); return; }
                for path in &mut *paths { path.state.polls = q_count.clone(); }
                for path in &mut *paths { path.state.phase = q_response.clone(); }
                for path in &mut *paths { path.state.verdict = if (V::from(q_response.clone() == V::from("HELD"))).truth() { V::from("DENIED") } else { self.verdict.clone() }; }
                for path in &mut *paths { path.state.outcome = V::from("WAIT"); }
            });
        });
        pub fn vars(&self) -> V { V::op("Tup", vec![self.route.clone(), self.phase.clone(), self.checked.clone(), self.cost.clone(), self.verdict.clone(), self.writes.clone(), self.polls.clone(), self.expired.clone(), self.reports.clone(), self.outcome.clone(), self.selection.clone()]) }
        pub fn next_action(&self) -> V { if (V::from(self.outcome.clone() == V::from("SUSPENDED"))).truth() { V::from("STOP") } else { if (V::from(self.phase.clone() == V::from("UNKNOWN"))).truth() { if (V::op("ilt", vec![self.polls.clone(), V::from(4)])).truth() { V::from("RECONCILE") } else { V::from("MANUAL_INQUIRY") } } else { if (V::from(self.verdict.clone() == V::from("PLATFORM"))).truth() { V::from("RESTORE") } else { if (V::from(self.verdict.clone() == V::from("REVOKED"))).truth() { V::from("REAPPROVE") } else { if (V::from(self.phase.clone() == V::from("HELD"))).truth() { V::from("REVIEW") } else { if (V::from(self.verdict.clone() == V::from("REPAIRABLE"))).truth() { if (V::op("ilt", vec![self.cost.clone(), V::from(3)])).truth() { V::from("REPAIR") } else { V::from("REVIEW") } } else { if (V::from(self.phase.clone() != V::from("MERGED"))).truth() { V::from("CONTINUE") } else { if (V::from(self.outcome.clone() == V::from("WAIT"))).truth() { V::from("OBSERVE") } else { if (V::from(self.outcome.clone() == V::from("OBSERVED"))).truth() { if (V::from(self.route.clone() == V::from("delegation"))).truth() { V::from("RESELECT") } else { V::from("CLOSE") } } else { if (V::from(self.outcome.clone() == V::from("REEVALUATE"))).truth() { if (V::from(self.route.clone() == V::from("individual"))).truth() { V::from("REPROPOSE") } else { if (V::from(self.selection.clone() == V::op("Set", vec![]))).truth() { V::from("COMPARE") } else { V::from("REFER") } } } else { if (V::from(self.outcome.clone() == V::from("OVERDUE"))).truth() { V::from("PAUSE") } else { if (V::from(self.outcome.clone() == V::from("NO_EXPANSION"))).truth() { V::from("LIMIT_SCOPE") } else { V::from("REVIEW") } } } } } } } } } } } } }
        action!(init, apply_init, "init", |self, paths| {
            branch(paths, (V::op("Set", vec![V::from("individual"), V::from("delegation")])).elements(), |paths, q_source| {
                for path in &mut *paths { path.state.route = q_source.clone(); }
                for path in &mut *paths { path.state.phase = V::from("ADMITTED"); }
                for path in &mut *paths { path.state.checked = V::from(false); }
                for path in &mut *paths { path.state.cost = V::from(0); }
                for path in &mut *paths { path.state.verdict = V::from("NONE"); }
                for path in &mut *paths { path.state.writes = V::from(0); }
                for path in &mut *paths { path.state.polls = V::from(0); }
                for path in &mut *paths { path.state.expired = V::from(false); }
                for path in &mut *paths { path.state.reports = V::op("Set", vec![]); }
                for path in &mut *paths { path.state.outcome = V::from("WAIT"); }
                for path in &mut *paths { path.state.selection = V::op("Set", vec![]); }
            });
        });
        action!(preflight, apply_preflight, "Preflight", |self, paths| {
            branch(paths, (V::op("Set", vec![V::from(true), V::from(false)])).elements(), |paths, q_ok| {
                if !(V::from(self.phase.clone() == V::from("ADMITTED"))).truth() { paths.clear(); return; }
                if !(V::from(!(self.checked.clone()).truth())).truth() { paths.clear(); return; }
                for path in &mut *paths { path.state.phase = if (q_ok.clone()).truth() { V::from("ADMITTED") } else { V::from("HELD") }; }
                for path in &mut *paths { path.state.checked = q_ok.clone(); }
                for path in &mut *paths { path.state.verdict = if (q_ok.clone()).truth() { V::from("NONE") } else { V::from("PREFLIGHT") }; }
                self.apply_keep_tracking(paths);
                if paths.is_empty() { return; }
            });
        });
        action!(reserve, apply_reserve, "Reserve", |self, paths| {
            if !(V::from((V::from((V::from(self.phase.clone() == V::from("ADMITTED"))).truth() && (self.checked.clone()).truth())).truth() || (V::from((V::from(self.phase.clone() == V::from("VERIFY"))).truth() && (V::from(self.verdict.clone() == V::from("REPAIRABLE"))).truth())).truth())).truth() { paths.clear(); return; }
            if !(V::op("ilt", vec![self.cost.clone(), V::from(3)])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.phase = V::from("VERIFY"); }
            for path in &mut *paths { path.state.cost = V::op("iadd", vec![self.cost.clone(), V::from(1)]); }
            for path in &mut *paths { path.state.verdict = V::from("NONE"); }
            self.apply_keep_tracking(paths);
            if paths.is_empty() { return; }
        });
        action!(verify, apply_verify, "Verify", |self, paths| {
            branch(paths, (V::op("Set", vec![V::from("PASS"), V::from("REPAIRABLE"), V::from("PLATFORM"), V::from("REVOKED")])).elements(), |paths, q_result| {
                if !(V::from(self.phase.clone() == V::from("VERIFY"))).truth() { paths.clear(); return; }
                if !(V::from(self.verdict.clone() == V::from("NONE"))).truth() { paths.clear(); return; }
                for path in &mut *paths { path.state.verdict = q_result.clone(); }
                self.apply_keep_tracking(paths);
                if paths.is_empty() { return; }
            });
        });
        action!(hold, apply_hold, "Hold", |self, paths| {
            if !(V::from(self.phase.clone() == V::from("VERIFY"))).truth() { paths.clear(); return; }
            if !(V::from((V::op("contains", vec![V::op("Set", vec![V::from("PLATFORM"), V::from("REVOKED")]), self.verdict.clone()])).truth() || (V::from((V::from(self.verdict.clone() == V::from("REPAIRABLE"))).truth() && (V::from(self.cost.clone() == V::from(3))).truth())).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.phase = V::from("HELD"); }
            self.apply_keep_tracking(paths);
            if paths.is_empty() { return; }
        });
        action!(submit_merge, apply_submit_merge, "SubmitMerge", |self, paths| {
            if !(V::from(self.phase.clone() == V::from("VERIFY"))).truth() { paths.clear(); return; }
            if !(V::from(self.verdict.clone() == V::from("PASS"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.phase = V::from("UNKNOWN"); }
            for path in &mut *paths { path.state.writes = V::op("iadd", vec![self.writes.clone(), V::from(1)]); }
            self.apply_keep_tracking(paths);
            if paths.is_empty() { return; }
        });
        action!(query, apply_query, "Query", |self, paths| {
            if !(V::op("ilt", vec![self.polls.clone(), V::from(4)])).truth() { paths.clear(); return; }
            self.apply_lookup(paths, V::op("iadd", vec![self.polls.clone(), V::from(1)]));
            if paths.is_empty() { return; }
        });
        action!(manual, apply_manual, "Manual", |self, paths| {
            self.apply_lookup(paths, self.polls.clone());
            if paths.is_empty() { return; }
        });
        action!(deadline, apply_deadline, "Deadline", |self, paths| {
            if !(V::from(self.phase.clone() == V::from("MERGED"))).truth() { paths.clear(); return; }
            if !(V::from(!(self.expired.clone()).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.expired = V::from(true); }
            for path in &mut *paths { path.state.outcome = if (V::from(self.outcome.clone() != V::from("WAIT"))).truth() { self.outcome.clone() } else { if (V::from(self.route.clone() == V::from("individual"))).truth() { V::from("NO_EXPANSION") } else { V::from("OVERDUE") } }; }
            self.apply_keep_job(paths);
            if paths.is_empty() { return; }
        });
        action!(report, apply_report, "Report", |self, paths| {
            branch(paths, (V::op("Set", vec![V::from("MET"), V::from("UNMET"), V::from("MISS")])).elements(), |paths, q_result| {
                let q_entry = if (V::from(!(self.expired.clone()).truth())).truth() { q_result.clone() } else { if (V::from(q_result.clone() == V::from("MISS"))).truth() { V::from("LATE_MISS") } else { V::from("LATE") } };
                if !(V::from(self.phase.clone() == V::from("MERGED"))).truth() { paths.clear(); return; }
                if !(V::from(!(V::op("contains", vec![self.reports.clone(), q_entry.clone()])).truth())).truth() { paths.clear(); return; }
                for path in &mut *paths { path.state.reports = V::op("union", vec![self.reports.clone(), V::op("Set", vec![q_entry.clone()])]); }
                for path in &mut *paths { path.state.outcome = if (V::from((V::from(q_result.clone() == V::from("MISS"))).truth() || (V::from(self.outcome.clone() == V::from("SUSPENDED"))).truth())).truth() { V::from("SUSPENDED") } else { if (V::from(q_entry.clone() == V::from("LATE"))).truth() { self.outcome.clone() } else { if (V::from(self.outcome.clone() != V::from("WAIT"))).truth() { if (V::from(self.route.clone() == V::from("delegation"))).truth() { V::from("SUSPENDED") } else { V::from("REVIEW") } } else { if (V::from(q_entry.clone() == V::from("MET"))).truth() { V::from("OBSERVED") } else { V::from("REEVALUATE") } } } }; }
                self.apply_keep_job(paths);
                if paths.is_empty() { return; }
            });
        });
        action!(select_alternative, apply_select_alternative, "SelectAlternative", |self, paths| {
            branch(paths, (V::op("powerset", vec![V::op("Set", vec![V::from("newEvidence"), V::from("differentMethod"), V::from("winner")])])).elements(), |paths, q_proof| {
                if !(V::from(self.route.clone() == V::from("delegation"))).truth() { paths.clear(); return; }
                if !(V::from(self.outcome.clone() == V::from("REEVALUATE"))).truth() { paths.clear(); return; }
                if !(V::from(self.selection.clone() == V::op("Set", vec![]))).truth() { paths.clear(); return; }
                if !(V::op("contains", vec![q_proof.clone(), V::from("newEvidence")])).truth() { paths.clear(); return; }
                if !(V::op("contains", vec![q_proof.clone(), V::from("differentMethod")])).truth() { paths.clear(); return; }
                if !(V::op("contains", vec![q_proof.clone(), V::from("winner")])).truth() { paths.clear(); return; }
                for path in &mut *paths { path.state.selection = q_proof.clone(); }
                self.apply_keep_job(paths);
                if paths.is_empty() { return; }
            });
        });
        action!(step, apply_step, "step", |self, paths| {
            branch(paths, 0..11, |paths, i| match i {
                0 => { self.apply_preflight(paths);
                if paths.is_empty() { return; } },
                1 => { self.apply_reserve(paths);
                if paths.is_empty() { return; } },
                2 => { self.apply_verify(paths);
                if paths.is_empty() { return; } },
                3 => { self.apply_hold(paths);
                if paths.is_empty() { return; } },
                4 => { self.apply_submit_merge(paths);
                if paths.is_empty() { return; } },
                5 => { self.apply_query(paths);
                if paths.is_empty() { return; } },
                6 => { self.apply_manual(paths);
                if paths.is_empty() { return; } },
                7 => { self.apply_deadline(paths);
                if paths.is_empty() { return; } },
                8 => { self.apply_report(paths);
                if paths.is_empty() { return; } },
                9 => { self.apply_select_alternative(paths);
                if paths.is_empty() { return; } },
                10 => { if !(V::op("contains", vec![V::op("Set", vec![V::from("MERGED"), V::from("HELD")]), self.phase.clone()])).truth() { paths.clear(); return; }
                self.apply_keep_tracking(paths);
                if paths.is_empty() { return; }
                self.apply_keep_job(paths);
                if paths.is_empty() { return; } },
                _ => unreachable!(),
            });
        });
    };
}

macro_rules! campaign_definitions {
    () => {
        pub fn reservation(&self) -> V { V::from(15) }
        pub fn impact(&self) -> V { V::op("Map", vec![V::op("Tup", vec![V::from("list"), V::from(12)]), V::op("Tup", vec![V::from("search"), V::from(5)]), V::op("Tup", vec![V::from("third"), V::from(3)]), V::op("Tup", vec![V::from("fourth"), V::from(2)]), V::op("Tup", vec![V::from("fifth"), V::from(1)])]) }
        pub fn a39(&self) -> V { V::op("Set", vec![V::from("list"), V::from("search")]) }
        pub fn commits(&self) -> V { V::op("List", vec![V::from("B"), V::from("M1"), V::from("M2"), V::from("M3"), V::from("M4")]) }
        pub fn trial_cost(&self) -> V { V::from(5) }
        pub fn limit(&self) -> V { V::from(4) }
        action!(open, apply_open, "Open", |self, paths, q_signed, q_budget, q_jobs| {
            for path in &mut *paths { path.state.ledger = V::op("Rec", vec![V::from("grant"), q_signed.clone(), V::from("stopped"), V::from(false), V::from("due"), V::from(true), V::from("budget"), q_budget.clone(), V::from("available"), q_jobs.clone(), V::from("phase"), V::from("READY"), V::from("current"), V::from(""), V::from("jobs"), V::op("List", vec![]), V::from("bases"), V::op("List", vec![]), V::from("head"), V::from("B"), V::from("reserved"), V::from(0), V::from("spent"), V::from(0), V::from("charges"), V::op("Set", vec![]), V::from("trial"), V::from(0), V::from("sent"), V::op("List", vec![]), V::from("merged"), V::op("List", vec![]), V::from("observed"), V::op("Set", vec![])]); }
        });
        pub fn count(&self) -> V { V::op("length", vec![(self.ledger.clone()).field("jobs")]) }
        pub fn active(&self) -> V { V::from((self.ledger.clone()).field("current") != V::from("")) }
        pub fn live(&self) -> V { V::from(((self.ledger.clone()).field("grant")).truth() && (V::from(!((self.ledger.clone()).field("stopped")).truth())).truth()) }
        pub fn pending(&self) -> V { V::op("exclude", vec![V::op("exclude", vec![(self.ledger.clone()).field("available"), (self.ledger.clone()).field("observed")]), V::op("Set", vec![(self.ledger.clone()).field("current")])]) }
        action!(tick, apply_tick, "Tick", |self, paths| {
            if !(V::from(!((self.ledger.clone()).field("due")).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.ledger = V::op("with", vec![self.ledger.clone(), V::from("due"), V::from(true)]); }
        });
        action!(stop, apply_stop, "Stop", |self, paths| {
            for path in &mut *paths { path.state.ledger = V::op("with", vec![self.ledger.clone(), V::from("stopped"), V::from(true)]); }
        });
        action!(restart, apply_restart, "Restart", |self, paths| {
        });
        action!(observe, apply_observe, "Observe", |self, paths, q_commit| {
            if !(V::from((self.ledger.clone()).field("phase") == V::from("MERGED"))).truth() { paths.clear(); return; }
            if !(V::from(q_commit.clone() == (self.ledger.clone()).field("head"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.ledger = V::op("with", vec![V::op("with", vec![V::op("with", vec![V::op("with", vec![self.ledger.clone(), V::from("phase"), V::from("READY")]), V::from("current"), V::from("")]), V::from("due"), V::from(false)]), V::from("observed"), V::op("union", vec![(self.ledger.clone()).field("observed"), V::op("Set", vec![(self.ledger.clone()).field("current")])])]); }
        });
        action!(init, apply_init, "init", |self, paths| {
            self.apply_open(paths, V::from(true), V::from(60), self.a39());
            if paths.is_empty() { return; }
        });
        pub fn decision(&self) -> V { if (V::from((self.ledger.clone()).field("phase") == V::from("UNKNOWN"))).truth() { V::from("RECONCILE") } else { if (V::from((V::from((V::from(!(self.live()).truth())).truth() || (V::op("igte", vec![self.count(), self.limit()])).truth())).truth() || (V::op("igt", vec![V::op("iadd", vec![(self.ledger.clone()).field("reserved"), self.reservation()]), (self.ledger.clone()).field("budget")])).truth())).truth() { V::from("HELD") } else { if (self.active()).truth() { V::from("WAIT") } else { if (V::from(self.pending() == V::op("Set", vec![]))).truth() { V::from("IDLE") } else { V::from("SELECT") } } } } }
        action!(authorize, apply_authorize, "Authorize", |self, paths, q_signer, q_id, q_base| {
            if !(self.live()).truth() { paths.clear(); return; }
            if !(V::from((self.ledger.clone()).field("phase") == V::from("RESERVED"))).truth() { paths.clear(); return; }
            if !(V::from(q_signer.clone() == V::from("authorizer"))).truth() { paths.clear(); return; }
            if !(V::from(q_id.clone() == (self.ledger.clone()).field("current"))).truth() { paths.clear(); return; }
            if !(V::from(q_base.clone() == (self.ledger.clone()).field("head"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.ledger = V::op("with", vec![self.ledger.clone(), V::from("phase"), V::from("AUTHORIZED")]); }
        });
        action!(charge, apply_charge, "Charge", |self, paths, q_a| {
            if !(self.live()).truth() { paths.clear(); return; }
            if !(V::from((self.ledger.clone()).field("phase") == V::from("AUTHORIZED"))).truth() { paths.clear(); return; }
            if !(V::from(q_a.clone() == V::op("iadd", vec![(self.ledger.clone()).field("trial"), V::from(1)]))).truth() { paths.clear(); return; }
            if !(V::op("ilte", vec![q_a.clone(), V::from(3)])).truth() { paths.clear(); return; }
            if !(V::from(!(V::op("contains", vec![(self.ledger.clone()).field("charges"), V::op("Tup", vec![(self.ledger.clone()).field("current"), q_a.clone()])])).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.ledger = V::op("with", vec![V::op("with", vec![V::op("with", vec![V::op("with", vec![self.ledger.clone(), V::from("trial"), q_a.clone()]), V::from("phase"), V::from("VERIFY")]), V::from("spent"), V::op("iadd", vec![(self.ledger.clone()).field("spent"), self.trial_cost()])]), V::from("charges"), V::op("union", vec![(self.ledger.clone()).field("charges"), V::op("Set", vec![V::op("Tup", vec![(self.ledger.clone()).field("current"), q_a.clone()])])])]); }
        });
        action!(repair, apply_repair, "Repair", |self, paths| {
            if !(self.live()).truth() { paths.clear(); return; }
            if !(V::from((self.ledger.clone()).field("phase") == V::from("VERIFY"))).truth() { paths.clear(); return; }
            if !(V::op("ilt", vec![(self.ledger.clone()).field("trial"), V::from(3)])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.ledger = V::op("with", vec![self.ledger.clone(), V::from("phase"), V::from("AUTHORIZED")]); }
        });
        action!(submit, apply_submit, "Submit", |self, paths, q_verified| {
            if !(self.live()).truth() { paths.clear(); return; }
            if !(V::from((self.ledger.clone()).field("phase") == V::from("VERIFY"))).truth() { paths.clear(); return; }
            if !(q_verified.clone()).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.ledger = V::op("with", vec![V::op("with", vec![self.ledger.clone(), V::from("phase"), V::from("UNKNOWN")]), V::from("sent"), V::op("append", vec![(self.ledger.clone()).field("sent"), (self.ledger.clone()).field("current")])]); }
        });
        action!(confirm, apply_confirm, "Confirm", |self, paths| {
            if !(V::from((self.ledger.clone()).field("phase") == V::from("UNKNOWN"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.ledger = V::op("with", vec![V::op("with", vec![V::op("with", vec![self.ledger.clone(), V::from("phase"), V::from("MERGED")]), V::from("head"), V::op("nth", vec![self.commits(), self.count()])]), V::from("merged"), V::op("append", vec![(self.ledger.clone()).field("merged"), V::op("nth", vec![self.commits(), self.count()])])]); }
        });
        pub fn accounting(&self) -> V { V::from((V::op("ilte", vec![self.count(), V::from(4)])).truth() && (V::from((self.ledger.clone()).field("reserved") == V::op("imul", vec![V::from(15), self.count()]))).truth() && (V::op("ilte", vec![(self.ledger.clone()).field("reserved"), (self.ledger.clone()).field("budget")])).truth() && (V::from((self.ledger.clone()).field("spent") == V::op("imul", vec![V::from(5), V::op("size", vec![(self.ledger.clone()).field("charges")])]))).truth() && (V::op("ilte", vec![(self.ledger.clone()).field("spent"), (self.ledger.clone()).field("reserved")])).truth() && (((self.ledger.clone()).field("charges")).higher("forall", |q_c| V::from(((V::op("indices", vec![(self.ledger.clone()).field("jobs")])).higher("exists", |q_i| V::from(V::op("nth", vec![(self.ledger.clone()).field("jobs"), q_i.clone()]) == V::op("item", vec![q_c.clone(), V::from(1)])))).truth() && (V::op("contains", vec![V::op("to", vec![V::from(1), V::from(3)]), V::op("item", vec![q_c.clone(), V::from(2)])])).truth()))).truth()) }
        pub fn sequential(&self) -> V { V::from((V::from(self.count() == V::op("iadd", vec![V::op("size", vec![(self.ledger.clone()).field("observed")]), if (self.active()).truth() { V::from(1) } else { V::from(0) }]))).truth() && (V::from(V::op("size", vec![(V::op("indices", vec![(self.ledger.clone()).field("jobs")])).higher("map", |q_i| V::op("nth", vec![(self.ledger.clone()).field("jobs"), q_i.clone()]))]) == self.count())).truth() && (V::from(V::op("length", vec![(self.ledger.clone()).field("bases")]) == self.count())).truth() && ((V::op("indices", vec![(self.ledger.clone()).field("bases")])).higher("forall", |q_i| V::from(V::op("nth", vec![(self.ledger.clone()).field("bases"), q_i.clone()]) == if (V::from(q_i.clone() == V::from(0))).truth() { V::from("B") } else { V::op("nth", vec![(self.ledger.clone()).field("merged"), V::op("isub", vec![q_i.clone(), V::from(1)])]) }))).truth() && (V::from(V::op("length", vec![(self.ledger.clone()).field("sent")]) == V::op("iadd", vec![V::op("length", vec![(self.ledger.clone()).field("merged")]), if (V::from((self.ledger.clone()).field("phase") == V::from("UNKNOWN"))).truth() { V::from(1) } else { V::from(0) }]))).truth() && (V::from(V::op("length", vec![(self.ledger.clone()).field("merged")]) == V::op("iadd", vec![V::op("size", vec![(self.ledger.clone()).field("observed")]), if (V::from((self.ledger.clone()).field("phase") == V::from("MERGED"))).truth() { V::from(1) } else { V::from(0) }]))).truth() && ((V::op("indices", vec![(self.ledger.clone()).field("sent")])).higher("forall", |q_i| V::from(V::op("nth", vec![(self.ledger.clone()).field("sent"), q_i.clone()]) == V::op("nth", vec![(self.ledger.clone()).field("jobs"), q_i.clone()])))).truth()) }
        action!(inspect, apply_inspect, "Inspect", |self, paths| {
            if !((self.ledger.clone()).field("due")).truth() { paths.clear(); return; }
            if !(V::from(self.decision() != V::from("SELECT"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.ledger = V::op("with", vec![self.ledger.clone(), V::from("due"), V::from(false)]); }
        });
        action!(reserve, apply_reserve, "Reserve", |self, paths, q_id| {
            if !((self.ledger.clone()).field("due")).truth() { paths.clear(); return; }
            if !(V::from(self.decision() == V::from("SELECT"))).truth() { paths.clear(); return; }
            if !(V::op("contains", vec![self.pending(), q_id.clone()])).truth() { paths.clear(); return; }
            if !((self.pending()).higher("forall", |q_other| V::op("igte", vec![V::op("get", vec![self.impact(), q_id.clone()]), V::op("get", vec![self.impact(), q_other.clone()])]))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.ledger = V::op("with", vec![V::op("with", vec![V::op("with", vec![V::op("with", vec![V::op("with", vec![V::op("with", vec![V::op("with", vec![self.ledger.clone(), V::from("due"), V::from(false)]), V::from("phase"), V::from("RESERVED")]), V::from("current"), q_id.clone()]), V::from("jobs"), V::op("append", vec![(self.ledger.clone()).field("jobs"), q_id.clone()])]), V::from("bases"), V::op("append", vec![(self.ledger.clone()).field("bases"), (self.ledger.clone()).field("head")])]), V::from("reserved"), V::op("iadd", vec![(self.ledger.clone()).field("reserved"), self.reservation()])]), V::from("trial"), V::from(0)]); }
        });
        pub fn safe(&self) -> V { V::from((self.accounting()).truth() && (self.sequential()).truth()) }
        action!(step, apply_step, "step", |self, paths| {
            branch(paths, 0..11, |paths, i| match i {
                0 => { self.apply_tick(paths);
                if paths.is_empty() { return; } },
                1 => { self.apply_inspect(paths);
                if paths.is_empty() { return; } },
                2 => { self.apply_restart(paths);
                if paths.is_empty() { return; } },
                3 => { self.apply_stop(paths);
                if paths.is_empty() { return; } },
                4 => { branch(paths, ((self.ledger.clone()).field("available")).elements(), |paths, q_id| {
                    self.apply_reserve(paths, q_id.clone());
                    if paths.is_empty() { return; }
                }); },
                5 => { self.apply_authorize(paths, V::from("authorizer"), (self.ledger.clone()).field("current"), (self.ledger.clone()).field("head"));
                if paths.is_empty() { return; } },
                6 => { self.apply_charge(paths, V::op("iadd", vec![(self.ledger.clone()).field("trial"), V::from(1)]));
                if paths.is_empty() { return; } },
                7 => { self.apply_repair(paths);
                if paths.is_empty() { return; } },
                8 => { self.apply_submit(paths, V::from(true));
                if paths.is_empty() { return; } },
                9 => { self.apply_confirm(paths);
                if paths.is_empty() { return; } },
                10 => { self.apply_observe(paths, (self.ledger.clone()).field("head"));
                if paths.is_empty() { return; } },
                _ => unreachable!(),
            });
        });
    };
}

macro_rules! certification_definitions {
    () => {
        pub fn writes(&self) -> V { V::op("List", vec![V::from("createRef"), V::from("createPR"), V::from("publishStatus"), V::from("merge")]) }
        pub fn failures(&self) -> V { V::op("Set", vec![V::from("clock"), V::from("scope"), V::from("evidence")]) }
        pub fn health(&self) -> V { if (V::op("contains", vec![V::op("Set", vec![V::from("SUSPENDED"), V::from("UNQUALIFIED"), V::from("REQUALIFYING")]), self.recorded.clone()])).truth() { self.recorded.clone() } else { if (V::from((V::op("igte", vec![self.now.clone(), V::from(4)])).truth() || (V::op("igte", vec![self.now.clone(), V::op("iadd", vec![self.heartbeat.clone(), V::from(2)])])).truth() || (V::from((V::op("igte", vec![self.now.clone(), V::from(3)])).truth() && (V::from(self.job.clone() != V::from("current"))).truth())).truth() || (V::op("contains", vec![self.faults.clone(), V::from("clock")])).truth() || (V::op("contains", vec![self.faults.clone(), V::from("evidence")])).truth())).truth() { V::from("UNKNOWN") } else { self.recorded.clone() } } }
        action!(keep_operations, apply_keep_operations, "keepOperations", |self, paths| {
        });
        action!(keep_clock, apply_keep_clock, "keepClock", |self, paths| {
        });
        pub fn vars(&self) -> V { V::op("Tup", vec![self.recorded.clone(), self.generation.clone(), self.now.clone(), self.heartbeat.clone(), self.job.clone(), self.faults.clone(), self.prepared.clone(), self.sent.clone(), self.applied.clone(), self.observed.clone()]) }
        pub fn unrestricted(&self) -> V { V::from(self.environment() == V::from("all")) }
        action!(init, apply_init, "init", |self, paths| {
            for path in &mut *paths { path.state.recorded = V::from("UNQUALIFIED"); }
            for path in &mut *paths { path.state.generation = V::from(0); }
            for path in &mut *paths { path.state.now = V::from(0); }
            for path in &mut *paths { path.state.heartbeat = V::from(0); }
            for path in &mut *paths { path.state.job = V::from("pending"); }
            for path in &mut *paths { path.state.faults = V::op("Set", vec![]); }
            for path in &mut *paths { path.state.prepared = V::from(false); }
            for path in &mut *paths { path.state.sent = V::from(0); }
            for path in &mut *paths { path.state.applied = V::from(0); }
            for path in &mut *paths { path.state.observed = V::from(0); }
        });
        pub fn valid(&self) -> V { V::from((V::from((V::from(self.health() == V::from("HEALTHY"))).truth() && (V::op("igte", vec![self.heartbeat.clone(), V::from(1)])).truth())).truth() && (V::from((V::from(self.generation.clone() == V::from(1))).truth() && (V::from(!(V::op("contains", vec![self.faults.clone(), V::from("scope")])).truth())).truth())).truth()) }
        action!(begin_qualification, apply_begin_qualification, "BeginQualification", |self, paths| {
            if !(V::op("contains", vec![V::op("Set", vec![V::from("UNQUALIFIED"), V::from("UNKNOWN"), V::from("DEGRADED"), V::from("SUSPENDED")]), self.health()])).truth() { paths.clear(); return; }
            if !(V::op("ilt", vec![self.generation.clone(), V::from(2)])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.recorded = V::from("REQUALIFYING"); }
            for path in &mut *paths { path.state.generation = V::op("iadd", vec![self.generation.clone(), V::from(1)]); }
            self.apply_keep_operations(paths);
            if paths.is_empty() { return; }
        });
        action!(grant, apply_grant, "Grant", |self, paths| {
            if !(V::from(self.recorded.clone() == V::from("REQUALIFYING"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.recorded = V::from("HEALTHY"); }
            for path in &mut *paths { path.state.now = V::from(0); }
            for path in &mut *paths { path.state.heartbeat = V::from(0); }
            for path in &mut *paths { path.state.job = V::from("pending"); }
            for path in &mut *paths { path.state.faults = V::op("Set", vec![]); }
            self.apply_keep_operations(paths);
            if paths.is_empty() { return; }
        });
        action!(tick, apply_tick, "Tick", |self, paths| {
            if !(V::op("contains", vec![V::op("Set", vec![V::from("HEALTHY"), V::from("DEGRADED")]), self.recorded.clone()])).truth() { paths.clear(); return; }
            if !(V::op("ilt", vec![self.now.clone(), V::from(4)])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.now = V::op("iadd", vec![self.now.clone(), V::from(1)]); }
            self.apply_keep_operations(paths);
            if paths.is_empty() { return; }
        });
        action!(report, apply_report, "Report", |self, paths| {
            if !(V::from(self.health() == V::from("HEALTHY"))).truth() { paths.clear(); return; }
            if !(V::op("ilt", vec![self.heartbeat.clone(), self.now.clone()])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.heartbeat = self.now.clone(); }
            self.apply_keep_operations(paths);
            if paths.is_empty() { return; }
        });
        action!(finish, apply_finish, "Finish", |self, paths| {
            branch(paths, (V::op("exclude", vec![V::op("Set", vec![V::from("current"), V::from("previous")]), V::op("Set", vec![self.job.clone()])])).elements(), |paths, q_result| {
                if !(V::from(self.health() == V::from("HEALTHY"))).truth() { paths.clear(); return; }
                if !(V::op("contains", vec![V::op("to", vec![V::from(1), V::from(2)]), self.now.clone()])).truth() { paths.clear(); return; }
                if !(V::from(self.job.clone() != V::from("current"))).truth() { paths.clear(); return; }
                for path in &mut *paths { path.state.job = q_result.clone(); }
                self.apply_keep_operations(paths);
                if paths.is_empty() { return; }
            });
        });
        action!(fail, apply_fail, "Fail", |self, paths| {
            branch(paths, (self.failures()).elements(), |paths, q_f| {
                if !(V::op("contains", vec![V::op("Set", vec![V::from("HEALTHY"), V::from("DEGRADED")]), self.recorded.clone()])).truth() { paths.clear(); return; }
                if !(V::from(!(V::op("contains", vec![self.faults.clone(), q_f.clone()])).truth())).truth() { paths.clear(); return; }
                for path in &mut *paths { path.state.faults = V::op("union", vec![self.faults.clone(), V::op("Set", vec![q_f.clone()])]); }
                self.apply_keep_operations(paths);
                if paths.is_empty() { return; }
            });
        });
        action!(stop, apply_stop, "Stop", |self, paths| {
            branch(paths, (V::op("Set", vec![V::from("SUSPENDED"), V::from("DEGRADED")])).elements(), |paths, q_status| {
                if !(V::op("contains", vec![V::op("Set", vec![V::from("HEALTHY"), V::from("DEGRADED"), V::from("UNKNOWN")]), self.recorded.clone()])).truth() { paths.clear(); return; }
                if !(V::from(!(V::from(self.recorded.clone() != V::from("HEALTHY"))).truth() || (V::from(q_status.clone() == V::from("SUSPENDED"))).truth())).truth() { paths.clear(); return; }
                for path in &mut *paths { path.state.recorded = q_status.clone(); }
                self.apply_keep_operations(paths);
                if paths.is_empty() { return; }
            });
        });
        action!(restore_inputs, apply_restore_inputs, "RestoreInputs", |self, paths| {
            if !(V::from(self.health() == V::from("UNKNOWN"))).truth() { paths.clear(); return; }
            if !(V::from(self.recorded.clone() != V::from("UNKNOWN"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.recorded = V::from("UNKNOWN"); }
            for path in &mut *paths { path.state.now = V::from(1); }
            for path in &mut *paths { path.state.heartbeat = V::from(1); }
            for path in &mut *paths { path.state.job = V::from("current"); }
            for path in &mut *paths { path.state.faults = V::op("Set", vec![]); }
            self.apply_keep_operations(paths);
            if paths.is_empty() { return; }
        });
        action!(apply, apply_apply, "Apply", |self, paths| {
            if !(V::op("ilt", vec![self.applied.clone(), self.sent.clone()])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.applied = self.sent.clone(); }
            self.apply_keep_clock(paths);
            if paths.is_empty() { return; }
        });
        action!(observe, apply_observe, "Observe", |self, paths| {
            if !(V::op("ilt", vec![self.observed.clone(), self.applied.clone()])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.observed = self.applied.clone(); }
            self.apply_keep_clock(paths);
            if paths.is_empty() { return; }
        });
        pub fn disturbance(&self) -> V { if (self.unrestricted()).truth() { V::from(true) } else { V::from((V::from(self.environment() == V::from("fault"))).truth() && (V::from((self.prepared.clone()).truth() || (V::op("igt", vec![self.sent.clone(), self.observed.clone()])).truth())).truth()) } }
        action!(read, apply_read, "Read", |self, paths| {
            if !(V::from(self.sent.clone() == self.observed.clone())).truth() { paths.clear(); return; }
            if !(V::op("ilt", vec![self.sent.clone(), V::op("length", vec![self.writes()])])).truth() { paths.clear(); return; }
            if !(self.valid()).truth() { paths.clear(); return; }
            if !(V::from(!(self.prepared.clone()).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.prepared = V::from(true); }
            self.apply_keep_clock(paths);
            if paths.is_empty() { return; }
        });
        action!(issue, apply_issue, "Issue", |self, paths| {
            if !(V::from((self.prepared.clone()).truth() && (self.valid()).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.prepared = V::from(false); }
            for path in &mut *paths { path.state.sent = V::op("iadd", vec![self.sent.clone(), V::from(1)]); }
            self.apply_keep_clock(paths);
            if paths.is_empty() { return; }
        });
        action!(step, apply_step, "step", |self, paths| {
            branch(paths, 0..12, |paths, i| match i {
                0 => { self.apply_begin_qualification(paths);
                if paths.is_empty() { return; } },
                1 => { self.apply_grant(paths);
                if paths.is_empty() { return; } },
                2 => { if (V::from(self.now.clone() == V::from(0))).truth() {
                    if !(V::from(true)).truth() { paths.clear(); return; }
                } else {
                    if !(self.disturbance()).truth() { paths.clear(); return; }
                }
                self.apply_tick(paths);
                if paths.is_empty() { return; } },
                3 => { self.apply_report(paths);
                if paths.is_empty() { return; } },
                4 => { self.apply_finish(paths);
                if paths.is_empty() { return; } },
                5 => { if !(self.disturbance()).truth() { paths.clear(); return; }
                branch(paths, 0..2, |paths, i| match i {
                    0 => { self.apply_fail(paths);
                    if paths.is_empty() { return; } },
                    1 => { self.apply_stop(paths);
                    if paths.is_empty() { return; } },
                    _ => unreachable!(),
                }); },
                6 => { self.apply_restore_inputs(paths);
                if paths.is_empty() { return; } },
                7 => { self.apply_read(paths);
                if paths.is_empty() { return; } },
                8 => { self.apply_issue(paths);
                if paths.is_empty() { return; } },
                9 => { self.apply_apply(paths);
                if paths.is_empty() { return; } },
                10 => { self.apply_observe(paths);
                if paths.is_empty() { return; } },
                11 => { if !(V::from(self.generation.clone() == V::from(2))).truth() { paths.clear(); return; }
                if !(V::op("contains", vec![V::op("Set", vec![V::from("SUSPENDED"), V::from("UNKNOWN"), V::from("DEGRADED")]), self.health()])).truth() { paths.clear(); return; }
                if !(V::from(self.observed.clone() == self.sent.clone())).truth() { paths.clear(); return; }
                self.apply_keep_clock(paths);
                if paths.is_empty() { return; }
                self.apply_keep_operations(paths);
                if paths.is_empty() { return; } },
                _ => unreachable!(),
            });
        });
    };
}

macro_rules! factory_definitions {
    () => {
        pub fn inputs(&self) -> V { V::op("Set", vec![V::from("base"), V::from("head"), V::from("policy"), V::from("profile"), V::from("evidence")]) }
        pub fn outcomes(&self) -> V { V::op("Set", vec![V::from("detected"), V::from("survived"), V::from("wrongReason"), V::from("unknown"), V::from("missing")]) }
        pub fn parents(&self) -> V { V::op("Set", vec![V::op("List", vec![V::from("base")]), V::op("List", vec![V::from("other")]), V::op("List", vec![V::from("base"), V::from("other")])]) }
        pub fn unrestricted(&self) -> V { V::from(self.environment() == V::from("all")) }
        action!(init, apply_init, "init", |self, paths| {
            for path in &mut *paths { path.state.phase = V::from("VERIFY"); }
            for path in &mut *paths { path.state.attempt = V::from(1); }
            for path in &mut *paths { path.state.passed = (self.checks()).higher("mapBy", |_| V::from(0)); }
            for path in &mut *paths { path.state.fresh = self.inputs(); }
            for path in &mut *paths { path.state.readers = V::op("Set", vec![]); }
            for path in &mut *paths { path.state.sends = V::from(0); }
            for path in &mut *paths { path.state.remote = V::from("none"); }
            for path in &mut *paths { path.state.proof = V::op("Rec", vec![V::from("attemptId"), V::from(0), V::from("normal"), V::from(false), V::from("results"), (self.mutants()).higher("mapBy", |_| V::from("missing")), V::from("parents"), V::op("List", vec![])]); }
        });
        action!(report, apply_report, "Report", |self, paths, q_c, q_a| {
            if !(V::from(self.phase.clone() == V::from("VERIFY"))).truth() { paths.clear(); return; }
            if !(V::from(q_a.clone() == self.attempt.clone())).truth() { paths.clear(); return; }
            if !(V::from(V::op("get", vec![self.passed.clone(), q_c.clone()]) != q_a.clone())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.passed = V::op("set", vec![self.passed.clone(), q_c.clone(), q_a.clone()]); }
        });
        action!(repair, apply_repair, "Repair", |self, paths| {
            if !(V::from(self.phase.clone() == V::from("VERIFY"))).truth() { paths.clear(); return; }
            if !(V::op("ilt", vec![self.attempt.clone(), self.limit()])).truth() { paths.clear(); return; }
            if !(V::from(self.fresh.clone() == self.inputs())).truth() { paths.clear(); return; }
            if !((self.checks()).higher("exists", |q_c| V::from(V::op("get", vec![self.passed.clone(), q_c.clone()]) != self.attempt.clone()))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.attempt = V::op("iadd", vec![self.attempt.clone(), V::from(1)]); }
        });
        action!(publish_from, apply_publish_from, "PublishFrom", |self, paths, q_attempts, q_controls, q_reports, q_histories| {
            if !(V::from(self.phase.clone() == V::from("VERIFY"))).truth() { paths.clear(); return; }
            if !(V::from(self.fresh.clone() == self.inputs())).truth() { paths.clear(); return; }
            if !((self.checks()).higher("forall", |q_c| V::from(V::op("get", vec![self.passed.clone(), q_c.clone()]) == self.attempt.clone()))).truth() { paths.clear(); return; }
            branch(paths, (q_attempts.clone()).elements(), |paths, q_receipt| {
                branch(paths, (q_controls.clone()).elements(), |paths, q_normal| {
                    branch(paths, (q_reports.clone()).elements(), |paths, q_results| {
                        branch(paths, (q_histories.clone()).elements(), |paths, q_parents| {
                            for path in &mut *paths { path.state.proof = V::op("Rec", vec![V::from("attemptId"), q_receipt.clone(), V::from("normal"), q_normal.clone(), V::from("results"), q_results.clone(), V::from("parents"), q_parents.clone()]); }
                            for path in &mut *paths { path.state.phase = if (V::from((q_normal.clone()).truth() && (V::from(q_receipt.clone() == self.attempt.clone())).truth() && ((self.mutants()).higher("forall", |q_m| V::from(V::op("get", vec![q_results.clone(), q_m.clone()]) == V::from("detected")))).truth() && (V::from(q_parents.clone() == V::op("List", vec![V::from("base")]))).truth())).truth() { V::from("PUBLISHED") } else { V::from("HELD") }; }
                        });
                    });
                });
            });
        });
        action!(read, apply_read, "Read", |self, paths, q_w| {
            if !(V::from(self.phase.clone() == V::from("PUBLISHED"))).truth() { paths.clear(); return; }
            if !(V::from(!(V::op("contains", vec![self.readers.clone(), q_w.clone()])).truth())).truth() { paths.clear(); return; }
            if !(V::from(self.fresh.clone() == self.inputs())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.readers = V::op("union", vec![self.readers.clone(), V::op("Set", vec![q_w.clone()])]); }
        });
        action!(issue, apply_issue, "Issue", |self, paths, q_w| {
            if !(V::from(self.phase.clone() == V::from("PUBLISHED"))).truth() { paths.clear(); return; }
            if !(V::op("contains", vec![self.readers.clone(), q_w.clone()])).truth() { paths.clear(); return; }
            if !(V::op("contains", vec![self.fresh.clone(), V::from("policy")])).truth() { paths.clear(); return; }
            if !(V::op("subseteq", vec![V::op("Set", vec![V::from("profile"), V::from("evidence")]), self.fresh.clone()])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.phase = V::from("ISSUED"); }
            for path in &mut *paths { path.state.sends = V::op("iadd", vec![self.sends.clone(), V::from(1)]); }
            for path in &mut *paths { path.state.remote = V::from("flight"); }
            for path in &mut *paths { path.state.readers = V::op("exclude", vec![self.readers.clone(), V::op("Set", vec![q_w.clone()])]); }
        });
        action!(invalidate, apply_invalidate, "Invalidate", |self, paths, q_i| {
            if !(V::from(self.phase.clone() != V::from("HELD"))).truth() { paths.clear(); return; }
            if !(V::op("contains", vec![self.fresh.clone(), q_i.clone()])).truth() { paths.clear(); return; }
            if !(V::op("contains", vec![V::op("Set", vec![V::from("none"), V::from("flight")]), self.remote.clone()])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.fresh = V::op("exclude", vec![self.fresh.clone(), V::op("Set", vec![q_i.clone()])]); }
        });
        action!(deliver, apply_deliver, "Deliver", |self, paths, q_outcome| {
            for path in &mut *paths { path.state.remote = q_outcome.clone(); }
        });
        action!(r#move, apply_move, "Move", |self, paths, q_target| {
            for path in &mut *paths { path.state.phase = q_target.clone(); }
        });
        pub fn vars(&self) -> V { V::op("Tup", vec![self.phase.clone(), self.attempt.clone(), self.passed.clone(), self.fresh.clone(), self.readers.clone(), self.sends.clone(), self.remote.clone(), self.proof.clone()]) }
        action!(publish, apply_publish, "Publish", |self, paths| {
            if (self.unrestricted()).truth() {
                self.apply_publish_from(paths, V::op("to", vec![V::from(1), self.attempt.clone()]), V::op("Set", vec![V::from(true), V::from(false)]), V::op("setOfMaps", vec![self.mutants(), self.outcomes()]), self.parents());
                if paths.is_empty() { return; }
            } else {
                self.apply_publish_from(paths, V::op("Set", vec![self.attempt.clone()]), V::op("Set", vec![V::from(true)]), V::op("Set", vec![(self.mutants()).higher("mapBy", |_| V::from("detected"))]), V::op("Set", vec![V::op("List", vec![V::from("base")])]));
                if paths.is_empty() { return; }
            }
        });
        action!(apply, apply_apply, "Apply", |self, paths| {
            if !(V::from(self.remote.clone() == V::from("flight"))).truth() { paths.clear(); return; }
            if !(V::op("subseteq", vec![V::op("Set", vec![V::from("base"), V::from("head")]), self.fresh.clone()])).truth() { paths.clear(); return; }
            self.apply_deliver(paths, V::from("applied"));
            if paths.is_empty() { return; }
        });
        action!(lose, apply_lose, "Lose", |self, paths| {
            if !(V::from(self.remote.clone() == V::from("flight"))).truth() { paths.clear(); return; }
            self.apply_deliver(paths, V::from("lost"));
            if paths.is_empty() { return; }
        });
        action!(deny, apply_deny, "Deny", |self, paths| {
            if !(V::from(self.remote.clone() == V::from("flight"))).truth() { paths.clear(); return; }
            self.apply_deliver(paths, V::from("denied"));
            if paths.is_empty() { return; }
        });
        action!(timeout, apply_timeout, "Timeout", |self, paths| {
            if !(V::from(self.phase.clone() == V::from("ISSUED"))).truth() { paths.clear(); return; }
            self.apply_move(paths, V::from("UNKNOWN"));
            if paths.is_empty() { return; }
        });
        action!(observe, apply_observe, "Observe", |self, paths| {
            if !(V::op("contains", vec![V::op("Set", vec![V::from("ISSUED"), V::from("UNKNOWN")]), self.phase.clone()])).truth() { paths.clear(); return; }
            if !(V::op("contains", vec![V::op("Set", vec![V::from("applied"), V::from("denied")]), self.remote.clone()])).truth() { paths.clear(); return; }
            self.apply_move(paths, if (V::from(self.remote.clone() == V::from("applied"))).truth() { V::from("MERGED") } else { V::from("HELD") });
            if paths.is_empty() { return; }
        });
        action!(hold, apply_hold, "Hold", |self, paths| {
            if !(V::op("contains", vec![V::op("Set", vec![V::from("VERIFY"), V::from("PUBLISHED")]), self.phase.clone()])).truth() { paths.clear(); return; }
            self.apply_move(paths, V::from("HELD"));
            if paths.is_empty() { return; }
        });
        action!(step, apply_step, "step", |self, paths| {
            branch(paths, 0..10, |paths, i| match i {
                0 => { branch(paths, (if (self.unrestricted()).truth() { self.checks() } else { (self.checks()).higher("filter", |q_k| V::from(V::op("get", vec![self.passed.clone(), q_k.clone()]) != self.attempt.clone())) }).elements(), |paths, q_c| {
                    branch(paths, (if (self.unrestricted()).truth() { V::op("to", vec![V::from(1), self.limit()]) } else { V::op("Set", vec![self.attempt.clone()]) }).elements(), |paths, q_a| {
                        self.apply_report(paths, q_c.clone(), q_a.clone());
                        if paths.is_empty() { return; }
                    });
                }); },
                1 => { if !(self.unrestricted()).truth() { paths.clear(); return; }
                self.apply_repair(paths);
                if paths.is_empty() { return; } },
                2 => { self.apply_publish(paths);
                if paths.is_empty() { return; } },
                3 => { branch(paths, (self.workers()).elements(), |paths, q_w| {
                    branch(paths, 0..2, |paths, i| match i {
                        0 => { self.apply_read(paths, q_w.clone());
                        if paths.is_empty() { return; } },
                        1 => { self.apply_issue(paths, q_w.clone());
                        if paths.is_empty() { return; } },
                        _ => unreachable!(),
                    });
                }); },
                4 => { branch(paths, (self.inputs()).elements(), |paths, q_i| {
                    if (self.unrestricted()).truth() {
                        if !(V::from(true)).truth() { paths.clear(); return; }
                    } else {
                        if !(V::from((V::from(self.environment() == V::from("fault"))).truth() && (V::from(self.readers.clone() != V::op("Set", vec![]))).truth())).truth() { paths.clear(); return; }
                    }
                    self.apply_invalidate(paths, q_i.clone());
                    if paths.is_empty() { return; }
                }); },
                5 => { self.apply_apply(paths);
                if paths.is_empty() { return; } },
                6 => { self.apply_observe(paths);
                if paths.is_empty() { return; } },
                7 => { if !(V::from(self.environment() != V::from("normal"))).truth() { paths.clear(); return; }
                branch(paths, 0..3, |paths, i| match i {
                    0 => { self.apply_lose(paths);
                    if paths.is_empty() { return; } },
                    1 => { self.apply_deny(paths);
                    if paths.is_empty() { return; } },
                    2 => { self.apply_timeout(paths);
                    if paths.is_empty() { return; } },
                    _ => unreachable!(),
                }); },
                8 => { if !(self.unrestricted()).truth() { paths.clear(); return; }
                self.apply_hold(paths);
                if paths.is_empty() { return; } },
                9 => { if !(V::from((V::op("contains", vec![V::op("Set", vec![V::from("MERGED"), V::from("HELD")]), self.phase.clone()])).truth() || (V::from((V::from(self.phase.clone() == V::from("UNKNOWN"))).truth() && (V::from(self.remote.clone() == V::from("lost"))).truth())).truth())).truth() { paths.clear(); return; }
                self.apply_move(paths, self.phase.clone());
                if paths.is_empty() { return; } },
                _ => unreachable!(),
            });
        });
    };
}

macro_rules! issue_wait_definitions {
    () => {
        pub fn outcomes(&self) -> V { V::op("Set", vec![V::from("edit"), V::from("dependency"), V::from("source"), V::from("ready")]) }
        action!(keep_orders, apply_keep_orders, "keepOrders", |self, paths| {
        });
        action!(keep_flags, apply_keep_flags, "keepFlags", |self, paths| {
        });
        pub fn row(&self, q_k: V, q_n: V) -> V { V::op("Rec", vec![V::from("kind"), q_k.clone(), V::from("delay"), q_n.clone(), V::from("left"), q_n.clone()]) }
        pub fn ids(&self) -> V { V::op("to", vec![V::from(1), self.n()]) }
        pub fn state(&self, q_i: V) -> V { if (V::op("contains", vec![self.completed.clone(), q_i.clone()])).truth() { V::from("COMPLETED") } else { if (self.stopped.clone()).truth() { V::from("SUSPENDED") } else { if (V::op("contains", vec![self.active.clone(), q_i.clone()])).truth() { V::from("IN_PROGRESS") } else { if (V::from((V::op("get", vec![self.facts.clone(), q_i.clone()])).field("kind") == V::from("unread"))).truth() { V::from("UNREAD") } else { if (V::from((V::op("get", vec![self.facts.clone(), q_i.clone()])).field("kind") == V::from("source"))).truth() { V::from("WAITING_FOR_SOURCE") } else { if (V::from((V::op("get", vec![self.facts.clone(), q_i.clone()])).field("kind") == V::from("dependency"))).truth() { V::from("WAITING_FOR_DEPENDENCIES") } else { if (V::from((V::op("get", vec![self.facts.clone(), q_i.clone()])).field("kind") == V::from("edit"))).truth() { V::from("WAITING_FOR_UPDATE") } else { V::from("READY") } } } } } } } }
        pub fn due(&self) -> V { (V::op("exclude", vec![self.ids(), self.completed.clone()])).higher("filter", |q_i| V::from((V::op("get", vec![self.facts.clone(), q_i.clone()])).field("left") == V::from(0))) }
        pub fn read_ids(&self) -> V { (self.ids()).higher("filter", |q_i| V::from((V::op("get", vec![self.pending.clone(), q_i.clone()])).field("kind") != V::from("unread"))) }
        pub fn delay(&self, q_i: V, q_k: V, q_changed: V) -> V { if (V::from(q_k.clone() == V::from("ready"))).truth() { V::from(0) } else { if (V::from((q_changed.clone()).truth() || (V::from(q_k.clone() != (V::op("get", vec![self.facts.clone(), q_i.clone()])).field("kind"))).truth())).truth() { V::from(1) } else { if (V::op("igt", vec![V::op("imul", vec![V::from(2), (V::op("get", vec![self.facts.clone(), q_i.clone()])).field("delay")]), self.cap()])).truth() { self.cap() } else { V::op("imul", vec![V::from(2), (V::op("get", vec![self.facts.clone(), q_i.clone()])).field("delay")]) } } } }
        action!(keep_scan, apply_keep_scan, "keepScan", |self, paths| {
        });
        pub fn blank(&self) -> V { (self.ids()).higher("mapBy", |_| self.row(V::from("unread"), V::from(0))) }
        pub fn vars(&self) -> V { V::op("Tup", vec![self.facts.clone(), self.pending.clone(), self.changes.clone(), self.active.clone(), self.completed.clone(), self.reserved.clone(), self.stopped.clone(), self.merged.clone(), self.rejected.clone()]) }
        action!(init, apply_init, "init", |self, paths| {
            for path in &mut *paths { path.state.facts = self.blank(); }
            for path in &mut *paths { path.state.pending = self.blank(); }
            for path in &mut *paths { path.state.changes = V::op("Set", vec![]); }
            for path in &mut *paths { path.state.active = V::op("Set", vec![]); }
            for path in &mut *paths { path.state.completed = V::op("Set", vec![]); }
            for path in &mut *paths { path.state.reserved = V::from(0); }
            for path in &mut *paths { path.state.stopped = V::from(false); }
            for path in &mut *paths { path.state.merged = V::from(false); }
            for path in &mut *paths { path.state.rejected = V::from(false); }
        });
        action!(fetch, apply_fetch, "Fetch", |self, paths, q_i, q_k, q_changed| {
            if !(V::from(!(self.stopped.clone()).truth())).truth() { paths.clear(); return; }
            if !(V::from(self.active.clone() == V::op("Set", vec![]))).truth() { paths.clear(); return; }
            if !(V::op("contains", vec![self.due(), q_i.clone()])).truth() { paths.clear(); return; }
            if !(V::from(!(V::op("contains", vec![self.read_ids(), q_i.clone()])).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.changes = if (V::from((q_changed.clone()).truth() || (V::from(q_k.clone() != (V::op("get", vec![self.facts.clone(), q_i.clone()])).field("kind"))).truth())).truth() { V::op("union", vec![self.changes.clone(), V::op("Set", vec![q_i.clone()])]) } else { self.changes.clone() }; }
            for path in &mut *paths { path.state.pending = V::op("set", vec![self.pending.clone(), q_i.clone(), self.row(q_k.clone(), self.delay(q_i.clone(), q_k.clone(), q_changed.clone()))]); }
            self.apply_keep_orders(paths);
            if paths.is_empty() { return; }
            self.apply_keep_flags(paths);
            if paths.is_empty() { return; }
        });
        action!(discard, apply_discard, "Discard", |self, paths| {
            if !(V::from(self.pending.clone() != self.blank())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.pending = self.blank(); }
            for path in &mut *paths { path.state.changes = V::op("Set", vec![]); }
            self.apply_keep_orders(paths);
            if paths.is_empty() { return; }
            self.apply_keep_flags(paths);
            if paths.is_empty() { return; }
        });
        action!(commit, apply_commit, "Commit", |self, paths, q_pick| {
            if !(V::from(!(self.stopped.clone()).truth())).truth() { paths.clear(); return; }
            if !(V::from(self.active.clone() == V::op("Set", vec![]))).truth() { paths.clear(); return; }
            if !(V::from(self.read_ids() == self.due())).truth() { paths.clear(); return; }
            if !(V::from(self.read_ids() != V::op("Set", vec![]))).truth() { paths.clear(); return; }
            if (V::from(q_pick.clone() == V::from(0))).truth() {
                if !(V::from(true)).truth() { paths.clear(); return; }
            } else {
                if !(V::from((V::op("contains", vec![self.read_ids(), q_pick.clone()])).truth() && (V::from((V::op("get", vec![self.pending.clone(), q_pick.clone()])).field("kind") == V::from("ready"))).truth())).truth() { paths.clear(); return; }
            }
            for path in &mut *paths { path.state.facts = (self.ids()).higher("mapBy", |q_i| if (V::op("contains", vec![self.read_ids(), q_i.clone()])).truth() { V::op("get", vec![self.pending.clone(), q_i.clone()]) } else { V::op("get", vec![self.facts.clone(), q_i.clone()]) }); }
            for path in &mut *paths { path.state.pending = self.blank(); }
            for path in &mut *paths { path.state.changes = V::op("Set", vec![]); }
            for path in &mut *paths { path.state.active = if (V::from(q_pick.clone() == V::from(0))).truth() { V::op("Set", vec![]) } else { V::op("Set", vec![q_pick.clone()]) }; }
            for path in &mut *paths { path.state.reserved = if (V::from(q_pick.clone() == V::from(0))).truth() { self.reserved.clone() } else { V::op("iadd", vec![self.reserved.clone(), V::from(15)]) }; }
            self.apply_keep_flags(paths);
            if paths.is_empty() { return; }
        });
        action!(tick, apply_tick, "Tick", |self, paths| {
            if !(V::from(!(self.stopped.clone()).truth())).truth() { paths.clear(); return; }
            if !(V::from(self.pending.clone() == self.blank())).truth() { paths.clear(); return; }
            if !(V::from(self.active.clone() == V::op("Set", vec![]))).truth() { paths.clear(); return; }
            if !((self.ids()).higher("exists", |q_i| V::op("igt", vec![(V::op("get", vec![self.facts.clone(), q_i.clone()])).field("left"), V::from(0)]))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.facts = (self.ids()).higher("mapBy", |q_i| { let q_row = V::op("get", vec![self.facts.clone(), q_i.clone()]); V::op("with", vec![q_row.clone(), V::from("left"), if (V::op("igt", vec![(q_row.clone()).field("left"), V::from(0)])).truth() { V::op("isub", vec![(q_row.clone()).field("left"), V::from(1)]) } else { V::from(0) }]) }); }
            self.apply_keep_orders(paths);
            if paths.is_empty() { return; }
            self.apply_keep_flags(paths);
            if paths.is_empty() { return; }
        });
        action!(stop, apply_stop, "Stop", |self, paths| {
            if !(V::from(!(self.stopped.clone()).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.stopped = V::from(true); }
            self.apply_keep_scan(paths);
            if paths.is_empty() { return; }
            self.apply_keep_orders(paths);
            if paths.is_empty() { return; }
        });
        action!(reject, apply_reject, "Reject", |self, paths| {
            if !(V::from(self.active.clone() != V::op("Set", vec![]))).truth() { paths.clear(); return; }
            if !(V::from(!(self.stopped.clone()).truth())).truth() { paths.clear(); return; }
            if !(V::from(!(self.merged.clone()).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.rejected = V::from(true); }
            for path in &mut *paths { path.state.stopped = V::from(true); }
            self.apply_keep_scan(paths);
            if paths.is_empty() { return; }
            self.apply_keep_orders(paths);
            if paths.is_empty() { return; }
        });
        action!(send_merge, apply_send_merge, "SendMerge", |self, paths| {
            if !(V::from(self.active.clone() != V::op("Set", vec![]))).truth() { paths.clear(); return; }
            if !(V::from(!(self.stopped.clone()).truth())).truth() { paths.clear(); return; }
            if !(V::from(!(self.merged.clone()).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.merged = V::from(true); }
            self.apply_keep_scan(paths);
            if paths.is_empty() { return; }
            self.apply_keep_orders(paths);
            if paths.is_empty() { return; }
        });
        action!(settle, apply_settle, "Settle", |self, paths| {
            if !(self.merged.clone()).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.completed = V::op("union", vec![self.completed.clone(), self.active.clone()]); }
            for path in &mut *paths { path.state.active = V::op("Set", vec![]); }
            for path in &mut *paths { path.state.merged = V::from(false); }
            self.apply_keep_scan(paths);
            if paths.is_empty() { return; }
        });
        action!(step, apply_step, "step", |self, paths| {
            branch(paths, 0..9, |paths, i| match i {
                0 => { branch(paths, (self.ids()).elements(), |paths, q_i| {
                    branch(paths, (self.outcomes()).elements(), |paths, q_k| {
                        branch(paths, (V::op("Set", vec![V::from(false), V::from(true)])).elements(), |paths, q_changed| {
                            self.apply_fetch(paths, q_i.clone(), q_k.clone(), q_changed.clone());
                            if paths.is_empty() { return; }
                        });
                    });
                }); },
                1 => { branch(paths, (V::op("to", vec![V::from(0), self.n()])).elements(), |paths, q_pick| {
                    self.apply_commit(paths, q_pick.clone());
                    if paths.is_empty() { return; }
                }); },
                2 => { self.apply_discard(paths);
                if paths.is_empty() { return; } },
                3 => { self.apply_tick(paths);
                if paths.is_empty() { return; } },
                4 => { self.apply_stop(paths);
                if paths.is_empty() { return; } },
                5 => { self.apply_reject(paths);
                if paths.is_empty() { return; } },
                6 => { self.apply_send_merge(paths);
                if paths.is_empty() { return; } },
                7 => { self.apply_settle(paths);
                if paths.is_empty() { return; } },
                8 => { if !(self.stopped.clone()).truth() { paths.clear(); return; }
                if !(V::from(!(self.merged.clone()).truth())).truth() { paths.clear(); return; }
                if !(V::from(self.pending.clone() == self.blank())).truth() { paths.clear(); return; }
                self.apply_keep_scan(paths);
                if paths.is_empty() { return; }
                self.apply_keep_orders(paths);
                if paths.is_empty() { return; }
                self.apply_keep_flags(paths);
                if paths.is_empty() { return; } },
                _ => unreachable!(),
            });
        });
    };
}

macro_rules! transactions_definitions {
    () => {
        pub fn feedback(&self) -> V { V::op("Rec", vec![V::from("reason"), V::from("GITHUB_PUBLICATION_HELD"), V::from("error"), V::from("GITHUB_WRITE_TOKEN_REQUIRED")]) }
        pub fn limit(&self) -> V { V::op("Rec", vec![V::from("reason"), V::from("LIMIT"), V::from("error"), V::from("none")]) }
        pub fn empty(&self) -> V { V::op("Rec", vec![V::from("reason"), V::from("none"), V::from("error"), V::from("none")]) }
        pub fn visible(&self, q_r: V) -> V { if (self.legacy()).truth() { (q_r.clone()).field("db") } else { (q_r.clone()).field("snapshot") } }
        pub fn eligible(&self, q_p: V) -> V { V::from(((q_p.clone()).field("valid")).truth() && (if ((q_p.clone()).field("notice")).truth() { V::from(V::op("size", vec![(q_p.clone()).field("stops")]) == V::from(1)) } else { V::from((q_p.clone()).field("stops") == V::op("Set", vec![])) }).truth()) }
        pub fn wait_state(&self, q_i: V) -> V { if (V::from((V::from(!(self.legacy()).truth())).truth() && (V::from(((q_i.clone()).field("closed")).truth() || ((q_i.clone()).field("assigned")).truth())).truth())).truth() { V::from("WAITING_FOR_UPDATE") } else { if ((q_i.clone()).field("source")).truth() { V::from("WAITING_FOR_SOURCE") } else { if (V::from((V::op("igt", vec![(q_i.clone()).field("blockedBy"), V::from(0)])).truth() || ((q_i.clone()).field("declared")).truth())).truth() { V::from("WAITING_FOR_DEPENDENCIES") } else { V::from("WAITING_FOR_UPDATE") } } } }
        pub fn reader(&self, q_reader_param: V) -> V { V::op("variant", vec![V::from("Reader"), q_reader_param.clone()]) }
        pub fn issuer(&self, q_issuer_param: V) -> V { V::op("variant", vec![V::from("Issuer"), q_issuer_param.clone()]) }
        pub fn restart(&self, q_restart_param: V) -> V { V::op("variant", vec![V::from("Restart"), q_restart_param.clone()]) }
        pub fn waiting(&self, q_waiting_param: V) -> V { V::op("variant", vec![V::from("Waiting"), q_waiting_param.clone()]) }
        pub fn monitor(&self, q_monitor_param: V) -> V { V::op("variant", vec![V::from("Monitor"), q_monitor_param.clone()]) }
        action!(check_input, apply_check_input, "CheckInput", |self, paths, q_r| {
            if !(V::from((q_r.clone()).field("pc") != V::from("done"))).truth() { paths.clear(); return; }
            if !(V::from(!((q_r.clone()).field("checked")).truth())).truth() { paths.clear(); return; }
            if !(V::op("ilt", vec![(q_r.clone()).field("age"), V::from(2)])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.monitor(V::op("with", vec![q_r.clone(), V::from("checked"), V::from(true)])); }
        });
        action!(age_input, apply_age_input, "AgeInput", |self, paths, q_r| {
            if !(V::op("ilt", vec![(q_r.clone()).field("age"), V::from(2)])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.monitor(V::op("with", vec![q_r.clone(), V::from("age"), V::op("iadd", vec![(q_r.clone()).field("age"), V::from(1)])])); }
        });
        action!(commit_input, apply_commit_input, "CommitInput", |self, paths, q_r| {
            if !((q_r.clone()).field("checked")).truth() { paths.clear(); return; }
            if !(V::from((self.legacy()).truth() || (V::op("ilt", vec![(q_r.clone()).field("age"), V::from(2)])).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.monitor(V::op("with", vec![V::op("with", vec![V::op("with", vec![q_r.clone(), V::from("checked"), V::from(false)]), V::from("committedAt"), (q_r.clone()).field("age")]), V::from("pc"), if (V::from((q_r.clone()).field("pc") == V::from("reserve"))).truth() { V::from("claim") } else { if (V::from((q_r.clone()).field("pc") == V::from("claim"))).truth() { V::from("send") } else { V::from("done") } }])); }
        });
        action!(read_scan, apply_read_scan, "ReadScan", |self, paths, q_r| {
            if !(V::from((q_r.clone()).field("pc") == V::from("start"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.reader(V::op("with", vec![V::op("with", vec![V::op("with", vec![q_r.clone(), V::from("pc"), V::from("scan")]), V::from("snapshot"), (q_r.clone()).field("db")]), V::from("scan"), (q_r.clone()).field("db")])); }
        });
        action!(book, apply_book, "Book", |self, paths, q_r| {
            if !(V::from((q_r.clone()).field("db") == V::from(0))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.reader(V::op("with", vec![q_r.clone(), V::from("db"), V::from(1)])); }
        });
        action!(read_usage, apply_read_usage, "ReadUsage", |self, paths, q_r| {
            if !(V::from((q_r.clone()).field("pc") == V::from("scan"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.reader(V::op("with", vec![V::op("with", vec![V::op("with", vec![q_r.clone(), V::from("pc"), V::from("usage")]), V::from("count"), self.visible(q_r.clone())]), V::from("reserved"), V::op("imul", vec![V::from(15), self.visible(q_r.clone())])])); }
        });
        action!(read_orders, apply_read_orders, "ReadOrders", |self, paths, q_r| {
            if !(V::from((q_r.clone()).field("pc") == V::from("usage"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.reader(V::op("with", vec![V::op("with", vec![q_r.clone(), V::from("pc"), V::from("returned")]), V::from("listed"), self.visible(q_r.clone())])); }
        });
        action!(check, apply_check, "Check", |self, paths, q_p| {
            if !(V::from((q_p.clone()).field("pc") == V::from("start"))).truth() { paths.clear(); return; }
            if !(self.eligible(q_p.clone())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.issuer(V::op("with", vec![q_p.clone(), V::from("pc"), V::from("checked")])); }
        });
        action!(revoke, apply_revoke, "Revoke", |self, paths, q_p| {
            if !(V::from(!(V::op("contains", vec![(q_p.clone()).field("stops"), V::from("REVOKED")])).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.issuer(V::op("with", vec![q_p.clone(), V::from("stops"), V::op("union", vec![(q_p.clone()).field("stops"), V::op("Set", vec![V::from("REVOKED")])])])); }
        });
        action!(expire, apply_expire, "Expire", |self, paths, q_p| {
            if !((q_p.clone()).field("valid")).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.issuer(V::op("with", vec![q_p.clone(), V::from("valid"), V::from(false)])); }
        });
        action!(claim, apply_claim, "Claim", |self, paths, q_p| {
            if !(V::from((q_p.clone()).field("pc") == V::from("checked"))).truth() { paths.clear(); return; }
            if !(V::from(!((q_p.clone()).field("issued")).truth())).truth() { paths.clear(); return; }
            if !(V::from((self.legacy()).truth() || (self.eligible(q_p.clone())).truth())).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.issuer(V::op("with", vec![V::op("with", vec![V::op("with", vec![V::op("with", vec![q_p.clone(), V::from("pc"), V::from("claimed")]), V::from("issued"), V::from(true)]), V::from("atClaim"), (q_p.clone()).field("stops")]), V::from("validAtClaim"), (q_p.clone()).field("valid")])); }
        });
        action!(send, apply_send, "Send", |self, paths, q_p| {
            if !(V::from((q_p.clone()).field("pc") == V::from("claimed"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.issuer(V::op("with", vec![V::op("with", vec![q_p.clone(), V::from("pc"), V::from("sent")]), V::from("sends"), V::op("iadd", vec![(q_p.clone()).field("sends"), V::from(1)])])); }
        });
        action!(lose_reply, apply_lose_reply, "LoseReply", |self, paths, q_p| {
            if !(V::op("contains", vec![V::op("Set", vec![V::from("claimed"), V::from("sent")]), (q_p.clone()).field("pc")])).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.issuer(V::op("with", vec![q_p.clone(), V::from("pc"), V::from("start")])); }
        });
        action!(record, apply_record, "Record", |self, paths, q_s| {
            if !(V::from((q_s.clone()).field("pc") == V::from("start"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.restart(V::op("with", vec![V::op("with", vec![V::op("with", vec![q_s.clone(), V::from("pc"), V::from("recorded")]), V::from("scans"), V::op("iadd", vec![(q_s.clone()).field("scans"), V::from(1)])]), V::from("saved"), if (self.legacy()).truth() { self.empty() } else { (q_s.clone()).field("report") }])); }
        });
        action!(crash, apply_crash, "Crash", |self, paths, q_s| {
            if !(V::from((q_s.clone()).field("pc") == V::from("recorded"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.restart(V::op("with", vec![V::op("with", vec![q_s.clone(), V::from("pc"), V::from("lost")]), V::from("report"), self.empty()])); }
        });
        action!(recover, apply_recover, "Recover", |self, paths, q_s| {
            if !(V::from((q_s.clone()).field("pc") == V::from("lost"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.restart(V::op("with", vec![V::op("with", vec![q_s.clone(), V::from("pc"), V::from("recorded")]), V::from("report"), if (V::from((q_s.clone()).field("saved") == self.empty())).truth() { self.limit() } else { (q_s.clone()).field("saved") }])); }
        });
        action!(finish, apply_finish, "Finish", |self, paths, q_s| {
            if !(V::from((q_s.clone()).field("pc") == V::from("recorded"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.restart(V::op("with", vec![V::op("with", vec![q_s.clone(), V::from("pc"), V::from("returned")]), V::from("wake"), if (V::from(((q_s.clone()).field("report")).field("reason") == V::from("GITHUB_PUBLICATION_HELD"))).truth() { V::from(60) } else { V::from(2) }])); }
        });
        action!(display, apply_display, "Display", |self, paths, q_d| {
            if !(V::from((q_d.clone()).field("pc") == V::from("start"))).truth() { paths.clear(); return; }
            for path in &mut *paths { path.state.t = self.waiting(V::op("with", vec![V::op("with", vec![q_d.clone(), V::from("pc"), V::from("returned")]), V::from("state"), self.wait_state((q_d.clone()).field("issue"))])); }
        });
        action!(init, apply_init, "init", |self, paths| {
            branch(paths, 0..5, |paths, i| match i {
                0 => { for path in &mut *paths { path.state.t = self.monitor(V::op("Rec", vec![V::from("pc"), V::from("reserve"), V::from("checked"), V::from(false), V::from("age"), V::from(0), V::from("committedAt"), V::from(0)])); } },
                1 => { for path in &mut *paths { path.state.t = self.reader(V::op("Rec", vec![V::from("pc"), V::from("start"), V::from("db"), V::from(0), V::from("snapshot"), V::from(0), V::from("scan"), V::from(0), V::from("count"), V::from(0), V::from("reserved"), V::from(0), V::from("listed"), V::from(0)])); } },
                2 => { branch(paths, (V::op("Set", vec![V::from("none"), V::from("ISSUE_BLOCKED"), V::from("ISSUE_ESCALATED")])).elements(), |paths, q_stop| {
                    for path in &mut *paths { path.state.t = self.issuer(V::op("Rec", vec![V::from("pc"), V::from("start"), V::from("notice"), V::from(q_stop.clone() != V::from("none")), V::from("stops"), if (V::from(q_stop.clone() == V::from("none"))).truth() { V::op("Set", vec![]) } else { V::op("Set", vec![q_stop.clone()]) }, V::from("valid"), V::from(true), V::from("atClaim"), V::op("Set", vec![]), V::from("validAtClaim"), V::from(true), V::from("issued"), V::from(false), V::from("sends"), V::from(0)])); }
                }); },
                3 => { branch(paths, (V::op("Set", vec![self.feedback(), self.limit()])).elements(), |paths, q_cause| {
                    for path in &mut *paths { path.state.t = self.restart(V::op("Rec", vec![V::from("pc"), V::from("start"), V::from("original"), q_cause.clone(), V::from("saved"), self.empty(), V::from("report"), q_cause.clone(), V::from("wake"), V::from(0), V::from("scans"), V::from(0)])); }
                }); },
                4 => { branch(paths, (V::op("Set", vec![V::from(false), V::from(true)])).elements(), |paths, q_closed| {
                    branch(paths, (V::op("Set", vec![V::from(false), V::from(true)])).elements(), |paths, q_assigned| {
                        branch(paths, (V::op("to", vec![V::from(0), V::from(1)])).elements(), |paths, q_blocked_by| {
                            branch(paths, (V::op("Set", vec![V::from(false), V::from(true)])).elements(), |paths, q_declared| {
                                branch(paths, (V::op("Set", vec![V::from(false), V::from(true)])).elements(), |paths, q_source| {
                                    paths.retain(|_row| (V::from(!(q_source.clone()).truth() || (V::from(!(V::from((V::from((V::from((q_closed.clone()).truth() || (q_assigned.clone()).truth())).truth() || (V::op("igt", vec![q_blocked_by.clone(), V::from(0)])).truth())).truth() || (q_declared.clone()).truth())).truth())).truth())).truth());
                                    paths.retain(|_row| (V::from(!(q_declared.clone()).truth() || (V::from(!(V::from((q_closed.clone()).truth() || (q_assigned.clone()).truth())).truth())).truth())).truth());
                                    for path in &mut *paths { path.state.t = self.waiting(V::op("Rec", vec![V::from("pc"), V::from("start"), V::from("state"), V::from(""), V::from("issue"), V::op("Rec", vec![V::from("closed"), q_closed.clone(), V::from("assigned"), q_assigned.clone(), V::from("blockedBy"), q_blocked_by.clone(), V::from("declared"), q_declared.clone(), V::from("source"), q_source.clone()])])); }
                                });
                            });
                        });
                    });
                }); },
                _ => unreachable!(),
            });
        });
        action!(step, apply_step, "step", |self, paths| {
            branch(paths, 0..2, |paths, i| match i {
                0 => { let variant = self.t.clone(); match variant.tag() {
                    "Monitor" => {let q_r = variant.payload(); branch(paths, 0..3, |paths, i| match i {
                        0 => { self.apply_check_input(paths, q_r.clone());
                        if paths.is_empty() { return; } },
                        1 => { self.apply_age_input(paths, q_r.clone());
                        if paths.is_empty() { return; } },
                        2 => { self.apply_commit_input(paths, q_r.clone());
                        if paths.is_empty() { return; } },
                        _ => unreachable!(),
                    });},
                    "Reader" => {let q_r = variant.payload(); branch(paths, 0..4, |paths, i| match i {
                        0 => { self.apply_read_scan(paths, q_r.clone());
                        if paths.is_empty() { return; } },
                        1 => { self.apply_book(paths, q_r.clone());
                        if paths.is_empty() { return; } },
                        2 => { self.apply_read_usage(paths, q_r.clone());
                        if paths.is_empty() { return; } },
                        3 => { self.apply_read_orders(paths, q_r.clone());
                        if paths.is_empty() { return; } },
                        _ => unreachable!(),
                    });},
                    "Issuer" => {let q_p = variant.payload(); branch(paths, 0..6, |paths, i| match i {
                        0 => { self.apply_check(paths, q_p.clone());
                        if paths.is_empty() { return; } },
                        1 => { self.apply_revoke(paths, q_p.clone());
                        if paths.is_empty() { return; } },
                        2 => { self.apply_expire(paths, q_p.clone());
                        if paths.is_empty() { return; } },
                        3 => { self.apply_claim(paths, q_p.clone());
                        if paths.is_empty() { return; } },
                        4 => { self.apply_send(paths, q_p.clone());
                        if paths.is_empty() { return; } },
                        5 => { self.apply_lose_reply(paths, q_p.clone());
                        if paths.is_empty() { return; } },
                        _ => unreachable!(),
                    });},
                    "Restart" => {let q_s = variant.payload(); branch(paths, 0..4, |paths, i| match i {
                        0 => { self.apply_record(paths, q_s.clone());
                        if paths.is_empty() { return; } },
                        1 => { self.apply_crash(paths, q_s.clone());
                        if paths.is_empty() { return; } },
                        2 => { self.apply_recover(paths, q_s.clone());
                        if paths.is_empty() { return; } },
                        3 => { self.apply_finish(paths, q_s.clone());
                        if paths.is_empty() { return; } },
                        _ => unreachable!(),
                    });},
                    "Waiting" => {let q_d = variant.payload(); self.apply_display(paths, q_d.clone());
                    if paths.is_empty() { return; }},
                    _ => panic!("unknown variant"),
                } },
                1 => {  },
                _ => unreachable!(),
            });
        });
    };
}

pub mod admission {
    use super::*;
    machine!(init, apply_step, ["init", "keepTime", "keepWork", "keepRecords", "Move", "Request", "Register", "Tick", "Invalidate", "Notify", "Restart", "Read", "Admit", "Delegate", "Adopt", "RejectStale", "Expire", "Finish", "Claim", "AdoptDelegated", "SignDelegated", "AdmitDelegated", "Send", "Reconcile", "Observe", "Release", "Work", "step"],
        ticket: "ticket",
        delegation: "delegation",
        readers: "readers",
        admitted: "admitted",
        restart_at: "restartAt",
        now: "now",
        due: "due",
        changed: "changed"
    );
    impl State {
        admission_definitions!();
    }
}

pub mod readiness {
    use super::*;
    machine!(init, apply_step, ["Record", "Change", "Adopt", "Request", "Approve", "Revise", "ReproductionFailed", "init", "Diagnose", "Invalidate", "Inspect", "step"],
        ledger: "ledger",
        viewer: "viewer",
        git_read: "gitRead",
        checked_revision: "checkedRevision",
        route: "route",
        revision: "revision",
        facts: "facts"
    );
    impl State {
        readiness_definitions!();
    }
}

pub mod application {
    use super::*;
    machine!(init, apply_step, ["DispatchInit", "Start", "Hold", "Observe", "Read", "Submit", "RejectBase", "Expire", "Decide", "Confirm", "SubmitAny", "DispatchNext", "keepNetwork", "ReleaseInit", "Local", "Prepare", "Revoke", "Claim", "Transmit", "Uncertain", "Resolve", "Record", "Stop", "DetectConflict", "Fenced", "ReleaseNext", "keepOutside", "init", "keepTrial", "Reserve", "Launch", "Receive", "Freeze", "Verify", "Violation", "keepWork", "Admit", "Recheck", "step"],
        phase: "phase",
        digest: "digest",
        attempt: "attempt",
        proof: "proof",
        handoffs: "handoffs",
        merge: "merge",
        observed: "observed",
        input: "input",
        live: "live",
        stage: "stage",
        remote: "remote",
        issued: "issued",
        sent: "sent",
        confirmed: "confirmed",
        launches: "launches",
        buffer: "buffer",
        failed_trees: "failedTrees",
        answer: "answer",
        candidate: "candidate",
        mandate: "mandate",
        snapshot: "snapshot",
        evidence: "evidence"
    );
    impl State {
        pub fn clients(&self) -> V { V::op("Set", vec![V::from(1)]) }
        dispatch_definitions!();
        release_definitions!();
        application_definitions!();
    }
}

pub mod dispatch {
    use super::*;
    machine!(init, apply_step, ["DispatchInit", "Start", "Hold", "Observe", "Read", "Submit", "RejectBase", "Expire", "Decide", "Confirm", "SubmitAny", "DispatchNext", "init", "step"],
        phase: "phase",
        digest: "digest",
        attempt: "attempt",
        proof: "proof",
        handoffs: "handoffs",
        merge: "merge",
        observed: "observed",
        input: "input"
    );
    impl State {
        pub fn clients(&self) -> V { V::op("Set", vec![V::from(1), V::from(2)]) }
        dispatch_definitions!();
        action!(init, apply_init, "init", |self, paths| {
self.apply_dispatch_init(paths);
if paths.is_empty() { return; }
});
        action!(step, apply_step, "step", |self, paths| {
self.apply_dispatch_next(paths);
if paths.is_empty() { return; }
});
    }
}

pub mod release {
    use super::*;
    machine!(init, apply_step, ["DispatchInit", "Start", "Hold", "Observe", "Read", "Submit", "RejectBase", "Expire", "Decide", "Confirm", "SubmitAny", "DispatchNext", "keepNetwork", "Prepare", "Revoke", "Claim", "Transmit", "Uncertain", "Resolve", "Record", "Stop", "DetectConflict", "Fenced", "ReleaseInit", "Local", "ReleaseNext", "init", "step"],
        phase: "phase",
        digest: "digest",
        attempt: "attempt",
        proof: "proof",
        handoffs: "handoffs",
        merge: "merge",
        observed: "observed",
        input: "input",
        issued: "issued",
        sent: "sent",
        confirmed: "confirmed",
        live: "live",
        stage: "stage",
        remote: "remote"
    );
    impl State {
        pub fn clients(&self) -> V { V::op("Set", vec![V::from(1), V::from(2)]) }
        dispatch_definitions!();
        release_definitions!();
        action!(init, apply_init, "init", |self, paths| {
self.apply_release_init(paths);
if paths.is_empty() { return; }
});
        action!(step, apply_step, "step", |self, paths| {
self.apply_release_next(paths);
if paths.is_empty() { return; }
});
    }
}

pub mod replay {
    use super::*;
    machine!(init, apply_step, ["DispatchInit", "Start", "Hold", "Observe", "Read", "Submit", "RejectBase", "Expire", "Decide", "Confirm", "SubmitAny", "DispatchNext", "init", "step"],
        phase: "phase",
        digest: "digest",
        attempt: "attempt",
        proof: "proof",
        handoffs: "handoffs",
        merge: "merge",
        observed: "observed",
        input: "input",
        i: "i"
    );
    impl State {
        pub fn clients(&self) -> V { V::op("Set", vec![V::from(1), V::from(2)]) }
        dispatch_definitions!();
        replay_definitions!();
    }
}

pub mod autonomy {
    use super::*;
    machine!(init, apply_step, ["keepJob", "keepTracking", "Lookup", "init", "Preflight", "Reserve", "Verify", "Hold", "SubmitMerge", "Query", "Manual", "Deadline", "Report", "SelectAlternative", "step"],
        verdict: "verdict",
        writes: "writes",
        polls: "polls",
        expired: "expired",
        reports: "reports",
        route: "route",
        outcome: "outcome",
        selection: "selection",
        phase: "phase",
        checked: "checked",
        cost: "cost"
    );
    impl State {
        autonomy_definitions!();
    }
}

pub mod campaign {
    use super::*;
    machine!(init, apply_step, ["Open", "Tick", "Stop", "Restart", "Observe", "init", "Authorize", "Charge", "Repair", "Submit", "Confirm", "Inspect", "Reserve", "step"],
        ledger: "ledger"
    );
    impl State {
        campaign_definitions!();
    }
}

pub mod certification {
    use super::*;
    machine!(init, apply_step, ["keepOperations", "keepClock", "init", "BeginQualification", "Grant", "Tick", "Report", "Finish", "Fail", "Stop", "RestoreInputs", "Apply", "Observe", "Read", "Issue", "step"],
        generation: "generation",
        now: "now",
        heartbeat: "heartbeat",
        job: "job",
        faults: "faults",
        prepared: "prepared",
        sent: "sent",
        applied: "applied",
        observed: "observed",
        recorded: "recorded"
    );
    impl State {
        pub fn environment(&self) -> V { V::from("all") }
        certification_definitions!();
    }
}

pub mod factory {
    use super::*;
    machine!(init, apply_step, ["init", "Report", "Repair", "PublishFrom", "Read", "Issue", "Invalidate", "Deliver", "Move", "Publish", "Apply", "Lose", "Deny", "Timeout", "Observe", "Hold", "step"],
        phase: "phase",
        attempt: "attempt",
        passed: "passed",
        fresh: "fresh",
        readers: "readers",
        sends: "sends",
        remote: "remote",
        proof: "proof"
    );
    impl State {
        pub fn environment(&self) -> V { V::from("all") }
        pub fn checks(&self) -> V { V::op("Set", vec![V::from("publicTest"), V::from("hiddenTest")]) }
        pub fn workers(&self) -> V { V::op("Set", vec![V::from("a"), V::from("b")]) }
        pub fn mutants(&self) -> V { V::op("Set", vec![V::from("wrongParent"), V::from("staleReceipt")]) }
        pub fn limit(&self) -> V { V::from(3) }
        factory_definitions!();
    }
}

pub mod factory_spots {
    use super::*;
    machine!(init, apply_step, ["init", "Report", "Repair", "PublishFrom", "Read", "Issue", "Invalidate", "Deliver", "Move", "Publish", "Apply", "Lose", "Deny", "Timeout", "Observe", "Hold", "step"],
        phase: "phase",
        attempt: "attempt",
        passed: "passed",
        fresh: "fresh",
        readers: "readers",
        sends: "sends",
        remote: "remote",
        proof: "proof"
    );
    impl State {
        pub fn environment(&self) -> V { V::from("all") }
        pub fn checks(&self) -> V { V::op("Set", vec![V::from("publicTest"), V::from("hiddenTest")]) }
        pub fn workers(&self) -> V { V::op("Set", vec![V::from("a"), V::from("b")]) }
        pub fn mutants(&self) -> V { V::op("Set", vec![V::from("wrongParent"), V::from("staleReceipt")]) }
        pub fn limit(&self) -> V { V::from(2) }
        factory_definitions!();
    }
}

pub mod issue_wait {
    use super::*;
    machine!(init, apply_step, ["keepOrders", "keepFlags", "keepScan", "init", "Fetch", "Discard", "Commit", "Tick", "Stop", "Reject", "SendMerge", "Settle", "step"],
        changes: "changes",
        active: "active",
        completed: "completed",
        reserved: "reserved",
        stopped: "stopped",
        merged: "merged",
        rejected: "rejected",
        facts: "facts",
        pending: "pending"
    );
    impl State {
        pub fn n(&self) -> V { V::from(2) }
        pub fn cap(&self) -> V { V::from(4) }
        issue_wait_definitions!();
    }
}

pub mod transactions {
    use super::*;
    machine!(init, apply_step, ["CheckInput", "AgeInput", "CommitInput", "ReadScan", "Book", "ReadUsage", "ReadOrders", "Check", "Revoke", "Expire", "Claim", "Send", "LoseReply", "Record", "Crash", "Recover", "Finish", "Display", "init", "step"],
        t: "t"
    );
    impl State {
        pub fn legacy(&self) -> V { V::from(false) }
        transactions_definitions!();
    }
}
