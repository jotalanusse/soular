mod stages;

fn main() {
    soular_corpus::run_stages(&stages::STAGES, stages::prepare);
}
