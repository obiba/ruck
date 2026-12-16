#
# Rock (Rust build) packages: make deb | rpm | docker
# The Debian and RPM packages install what Rock's Java packages install (same name, paths,
# service, /etc/rock and /etc/default/rock), with the Rust binary in place of the JVM.
#

version ?= $(shell sed -n 's/^version = "\(.*\)"/\1/p' ../rust/app/Cargo.toml | head -1)
arch ?= $(shell dpkg --print-architecture 2>/dev/null || echo amd64)
image ?= obiba/rock:rust
rock_image ?= obiba/rock:latest
target = $(CURDIR)/target
stage = $(target)/stage
binary = ../rust/app/target/release/rock

all: deb rpm

# The home directory is remapped so the binary holds no local paths.
$(binary):
	RUSTFLAGS="--remap-path-prefix=$(HOME)=~" cargo build --release --locked --manifest-path ../rust/app/Cargo.toml

# The installed tree, as Rock's packages lay it out.
stage: $(binary)
	rm -rf $(stage) && mkdir -p $(stage)/usr/share/rock-$(version)/bin $(stage)/usr/lib/systemd/system \
	  $(stage)/etc/default $(stage)/etc/rock $(stage)/var/lib/rock $(stage)/var/log/rock
	install -m 755 $(binary) start.sh $(stage)/usr/share/rock-$(version)/bin/
	cp -r conf $(stage)/usr/share/rock-$(version)/conf
	install -m 640 conf/* $(stage)/etc/rock/
	install -m 644 rock.service $(stage)/usr/lib/systemd/system/
	install -m 644 rock.default $(stage)/etc/default/rock
	chmod -R go-w $(stage)

deb: stage
	rm -rf $(target)/deb && cp -a $(stage) $(target)/deb && mkdir -p $(target)/deb/DEBIAN
	sed -e 's/@version@/$(version)/' -e 's/@arch@/$(arch)/' deb/control.in > $(target)/deb/DEBIAN/control
	printf '/etc/default/rock\n' > $(target)/deb/DEBIAN/conffiles
	cd conf && for f in *; do printf '/etc/rock/%s\n' "$$f" >> $(target)/deb/DEBIAN/conffiles; done
	for s in preinst postinst prerm postrm; do sed '/#DEBHELPER#/d' deb/$$s > $(target)/deb/DEBIAN/$$s; chmod 755 $(target)/deb/DEBIAN/$$s; done
	dpkg-deb --root-owner-group --build $(target)/deb $(target)/rock_$(version)_$(arch).deb

rpm: stage
	mkdir -p $(target)/rpm
	sed -e 's/@version@/$(version)/g' -e 's|@stage@|$(stage)|' \
	  -e '/@preinstall@/{r rpm/preinstall.sh' -e 'd}' -e '/@postinstall@/{r rpm/postinstall.sh' -e 'd}' \
	  -e '/@pretrans@/{r rpm/pretrans.sh' -e 'd}' -e '/@posttrans@/{r rpm/posttrans.sh' -e 'd}' \
	  -e '/@prerm@/{r rpm/prerm.sh' -e 'd}' -e '/@postrm@/{r rpm/postrm.sh' -e 'd}' \
	  rpm/rock.spec.in > $(target)/rpm/rock.spec
	rpmbuild -bb --define "_topdir $(target)/rpm" --define "_rpmdir $(target)" $(target)/rpm/rock.spec

docker:
	docker build --build-arg ROCK_IMAGE=$(rock_image) -f docker/Dockerfile -t $(image) ..

clean:
	rm -rf $(target)

.PHONY: all stage deb rpm docker clean
