#
# Ruck packages: make deb | rpm
# The ruck service: /usr/share/ruck, /etc/ruck, /etc/default/ruck, /var/lib/ruck, /var/log/ruck,
# ruck.service run as the ruck user. Nothing is shared with an installed Rock.
#

version ?= $(shell sed -n 's/^version = "\(.*\)"/\1/p' ../rust/app/Cargo.toml | head -1)
arch ?= $(shell dpkg --print-architecture 2>/dev/null || echo amd64)
target = $(CURDIR)/target
stage = $(target)/stage
binary = ../rust/app/target/release/ruck

all: deb rpm

# The home directory is remapped so the binary holds no local paths.
$(binary):
	RUSTFLAGS="--remap-path-prefix=$(HOME)=~" cargo build --release --locked --manifest-path ../rust/app/Cargo.toml

# The installed tree.
stage: $(binary)
	rm -rf $(stage) && mkdir -p $(stage)/usr/share/ruck-$(version)/bin $(stage)/usr/lib/systemd/system \
	  $(stage)/etc/default $(stage)/etc/ruck $(stage)/var/lib/ruck $(stage)/var/log/ruck
	install -m 755 $(binary) start.sh $(stage)/usr/share/ruck-$(version)/bin/
	cp -r conf $(stage)/usr/share/ruck-$(version)/conf
	install -m 640 conf/* $(stage)/etc/ruck/
	install -m 644 ruck.service $(stage)/usr/lib/systemd/system/
	install -m 644 ruck.default $(stage)/etc/default/ruck
	chmod -R go-w $(stage)

deb: stage
	rm -rf $(target)/deb && cp -a $(stage) $(target)/deb && mkdir -p $(target)/deb/DEBIAN
	sed -e 's/@version@/$(version)/' -e 's/@arch@/$(arch)/' deb/control.in > $(target)/deb/DEBIAN/control
	printf '/etc/default/ruck\n' > $(target)/deb/DEBIAN/conffiles
	cd conf && for f in *; do printf '/etc/ruck/%s\n' "$$f" >> $(target)/deb/DEBIAN/conffiles; done
	for s in preinst postinst prerm postrm; do sed '/#DEBHELPER#/d' deb/$$s > $(target)/deb/DEBIAN/$$s; chmod 755 $(target)/deb/DEBIAN/$$s; done
	dpkg-deb --root-owner-group --build $(target)/deb $(target)/ruck_$(version)_$(arch).deb

rpm: stage
	mkdir -p $(target)/rpm
	sed -e 's/@version@/$(version)/g' -e 's|@stage@|$(stage)|' \
	  -e '/@preinstall@/{r rpm/preinstall.sh' -e 'd}' -e '/@postinstall@/{r rpm/postinstall.sh' -e 'd}' \
	  -e '/@posttrans@/{r rpm/posttrans.sh' -e 'd}' \
	  -e '/@prerm@/{r rpm/prerm.sh' -e 'd}' -e '/@postrm@/{r rpm/postrm.sh' -e 'd}' \
	  rpm/ruck.spec.in > $(target)/rpm/ruck.spec
	rpmbuild -bb --define "_topdir $(target)/rpm" --define "_rpmdir $(target)" $(target)/rpm/ruck.spec

clean:
	rm -rf $(target)

.PHONY: all stage deb rpm clean
