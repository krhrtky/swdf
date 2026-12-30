use swdf_spec::{check_contract, check_qualification, digest, valid};

include!(concat!(env!("OUT_DIR"), "/variants.rs"));

fn main() {
    swdf_spec::autonomy::verify_examples();
    swdf_spec::verify(check_contract::decide, check_qualification::decide, mutated);
}
