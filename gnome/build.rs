fn main() {
    glib_build_tools::compile_resources(&["data"], "data/meron.gresource.xml", "meron.gresource");
}
