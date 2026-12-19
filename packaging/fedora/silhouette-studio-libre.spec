# Built by packaging/fedora/build-rpm.sh, which passes the version and puts
# the committed state of the checkout in SOURCES as %{name}.tar.gz.
%global debug_package %{nil}

Name:           silhouette-studio-libre
Version:        %{ssl_version}
Release:        1%{?dist}
Summary:        Local-only cutting-design app for Silhouette cutters
License:        GPL-2.0-only
URL:            https://github.com/tr0llslay3r/silhouette-studio-libre
Source0:        %{name}.tar.gz

BuildRequires:  cargo
BuildRequires:  rust
BuildRequires:  gcc
BuildRequires:  potrace-devel
BuildRequires:  dejavu-sans-fonts
BuildRequires:  systemd-rpm-macros

# Loaded at run time, so rpm's library scan doesn't see them.
Requires:       libglvnd-egl
Requires:       libglvnd-glx
Requires:       libxkbcommon
Requires:       libwayland-client
Requires:       libwayland-cursor
Requires:       libwayland-egl
Requires:       libX11
Requires:       libX11-xcb
Requires:       libXcursor
Requires:       libXi
Requires:       libXrandr
Requires:       systemd-udev
Recommends:     xdg-desktop-portal

%description
Design and cut for the Silhouette Cameo without an account or the cloud:
shapes, text, DXF and image import with tracing, Silhouette Studio .studio3
files, cut preview, and sending jobs to the cutter over USB.

%prep
%setup -q -c

%build
cargo build --locked --release -p ssl-app \
  --config "build.rustflags=[\"--remap-path-prefix=$PWD=/build\"]"

%check
HOME=$PWD/test-home cargo test --locked --workspace -q

%install
install -Dm755 target/release/silhouette-studio-libre %{buildroot}%{_bindir}/silhouette-studio-libre
install -Dm644 packaging/linux/silhouette-studio-libre.desktop %{buildroot}%{_datadir}/applications/silhouette-studio-libre.desktop
install -Dm644 packaging/linux/silhouette-studio-libre.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/silhouette-studio-libre.svg
install -Dm644 packaging/linux/70-silhouette-cutters.rules %{buildroot}%{_udevrulesdir}/70-silhouette-cutters.rules

%post
%udev_rules_update

%postun
%udev_rules_update

%files
%license LICENSE NOTICE.md
%doc README.md
%{_bindir}/silhouette-studio-libre
%{_datadir}/applications/silhouette-studio-libre.desktop
%{_datadir}/icons/hicolor/scalable/apps/silhouette-studio-libre.svg
%{_udevrulesdir}/70-silhouette-cutters.rules
