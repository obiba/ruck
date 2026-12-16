systemctl daemon-reload >/dev/null 2>&1 || :
case "$1" in
	0)
    # Package removal, not upgrade
    unlink /usr/share/ruck
    # Remove logs and data
    rm -rf /var/lib/ruck /var/log/ruck /etc/ruck /usr/share/ruck-*
  ;;
  1)
    # Package upgrade, not removal
    find /usr/share/ruck-* -empty -type d -delete
    systemctl try-restart ruck.service >/dev/null 2>&1 || :
  ;;
esac
