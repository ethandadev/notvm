// What the render server is started with. The program that starts it may have files open that the server must never see,
// such as the disk of the machine. This one opens a file without close-on-exec, has virglrenderer start this same program
// in the place of the server, and looks at what it holds: the three standard streams and its socket, and nothing else.
//
//   cc -O1 $(pkg-config --cflags virglrenderer) -o descriptors descriptors.c $(pkg-config --libs virglrenderer)
//   ./descriptors          (PKG_CONFIG_PATH: lib/pkgconfig of what scripts/build-virgl.sh made)
#include <fcntl.h>
#include <mach-o/dyld.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <virglrenderer.h>

static void write_fence(void *cookie, uint32_t fence) { (void)cookie, (void)fence; }

// In the place of the server: counts what is open besides the standard streams and the socket.
static int serve(int socket_fd) {
    FILE *out = fopen(getenv("DESCRIPTORS_OUT"), "w");
    if (!out) return 1;
    int extra = 0;
    for (int fd = 3; fd < getdtablesize(); fd++) {
        char path[1024] = "";
        if (fd == socket_fd || fd == fileno(out) || fcntl(fd, F_GETFD) < 0) continue;
        fcntl(fd, F_GETPATH, path);
        fprintf(out, "WRONG descriptor %d is open: %s\n", fd, path);
        extra++;
    }
    fprintf(out, fcntl(socket_fd, F_GETFD) < 0 ? "WRONG no socket\n" : "%d besides the socket\n", extra);
    return fclose(out);
}

int main(int count, char **words) {
    if (count == 3 && !strcmp(words[1], "--socket-fd")) return serve(atoi(words[2]));

    char self[4096], out[] = "/tmp/descriptors.XXXXXX";
    uint32_t size = sizeof self;
    if (_NSGetExecutablePath(self, &size)) return 1;
    int report = mkstemp(out);
    // What must not get there: one low descriptor and one high.
    int low = open("/etc/hosts", O_RDONLY), high = fcntl(low, F_DUPFD, 200);
    if (report < 0 || low < 0 || high < 0) return perror("open"), 1;
    setenv("DESCRIPTORS_OUT", out, 1);
    setenv("RENDER_SERVER_EXEC_PATH", self, 1);

    static struct virgl_renderer_callbacks callbacks = {.version = 1, .write_fence = write_fence};
    static int cookie;
    int flags = VIRGL_RENDERER_VENUS | VIRGL_RENDERER_NO_VIRGL | VIRGL_RENDERER_RENDER_SERVER;
    if (virgl_renderer_init(&cookie, flags, &callbacks)) return printf("WRONG virgl_renderer_init failed\n"), 1;

    char text[4096] = "";
    for (int i = 0; i < 100 && !strstr(text, "socket"); i++) {
        usleep(50000);
        ssize_t got = pread(report, text, sizeof text - 1, 0);
        text[got > 0 ? got : 0] = 0;
    }
    unlink(out);
    int right = !strcmp(text, "0 besides the socket\n");
    printf("%s%s\n", text[0] ? text : "no answer\n", right ? "ok" : "WRONG");
    // Those of this process are still open; only the server's are gone.
    if (fcntl(low, F_GETFD) < 0 || fcntl(high, F_GETFD) < 0) return printf("WRONG closed here too\n"), 1;
    return !right;
}
