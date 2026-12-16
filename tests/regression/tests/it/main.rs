mod agent;
mod brush;
mod desktop;
mod document;
mod editor;
mod harness;
mod recovery;
mod session;
mod workspace;

type TestResult<T> = Result<T, Box<dyn std::error::Error>>;
