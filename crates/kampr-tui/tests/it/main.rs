#[global_allocator]
static ALLOCATOR: kampr_testkit::alloc::Counting = kampr_testkit::alloc::Counting;

mod adding;
mod alerts;
mod approvals;
mod arrange;
mod copy;
mod desk;
mod docker;
mod docker_rows;
mod filters;
mod fleet;
mod graphics;
mod history;
mod images;
mod keys;
mod layouts;
mod links;
mod manage;
mod menus;
mod narrow;
mod order;
mod pairing;
mod paste;
mod pictures;
mod pointer;
#[path = "../support/press.rs"]
mod press;
mod rebind;
mod remember;
mod render_alloc;
mod restore;
mod route;
mod settings;
mod shell;
mod surface;
mod themes;
mod waiting;
