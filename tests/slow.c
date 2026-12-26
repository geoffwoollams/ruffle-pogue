/* A disk that takes eight seconds for each file: to be loaded into the program with LD_PRELOAD */
#include <sys/stat.h>
#include <unistd.h>

int fsync(int file)
{
    struct stat what;
    if (fstat(file, &what) == 0 && S_ISREG(what.st_mode))
        usleep(8000000);
    return 0;
}
