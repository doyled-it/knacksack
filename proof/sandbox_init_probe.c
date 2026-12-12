/* Apply a Seatbelt profile in-process with sandbox_init, then exec a command.
   This is what a native `knacksack exec` would do instead of spawning sandbox-exec.
   build: cc -o sandbox_init_probe sandbox_init_probe.c
   usage: sandbox_init_probe WRITABLE_DIR -- COMMAND [ARGS...] */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

extern int sandbox_init(const char *profile, unsigned long long flags, char **errorbuf);
extern void sandbox_free_error(char *errorbuf);

int main(int argc, char **argv) {
  if (argc < 4 || strcmp(argv[2], "--") != 0) { fprintf(stderr, "usage\n"); return 64; }
  char profile[4096];
  snprintf(profile, sizeof profile,
    "(version 1)(deny default)(allow process*)(allow signal (target self))(allow sysctl-read)"
    "(allow mach-lookup)(allow ipc-posix-shm)(allow file-read*)"
    "(allow file-write* (literal \"/dev/null\") (literal \"/dev/tty\") (subpath \"%s\"))(deny network*)", argv[1]);
  char *err = NULL;
  if (sandbox_init(profile, 0, &err) != 0) { fprintf(stderr, "sandbox_init: %s\n", err); return 71; }
  execvp(argv[3], argv + 3);
  perror("exec");
  return 127;
}
