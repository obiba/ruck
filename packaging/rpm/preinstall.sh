getent group ruck >/dev/null || groupadd -r ruck
getent passwd ruck >/dev/null || \
	  useradd -r -g ruck -d /var/lib/ruck -s /sbin/nologin -c "ruck service user" ruck
exit 0
