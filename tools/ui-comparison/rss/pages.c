#include <mach-o/dyld.h>
#include <mach-o/getsect.h>
#include <mach/mach.h>
#include <mach/mach_vm.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static void *worker(void *unused) {
    (void)unused;
    sleep(3);
    const struct mach_header_64 *header = (const void *)_dyld_get_image_header(0);
    unsigned long size;
    const void *text = getsegmentdata(header, "__TEXT", &size);
    if (!text)
        return NULL;
    size_t page_size = getpagesize();
    mach_vm_size_t count = size / page_size;
    int *states = calloc(count, sizeof(*states));
    if (!states)
        return NULL;
    // Query only this probe's main executable. Emit a bitmap of signature
    // validation marks, never addresses or executable content.
    kern_return_t status = mach_vm_page_range_query(mach_task_self(), (mach_vm_address_t)text,
                                                    size, (mach_vm_address_t)states, &count);
    fprintf(stderr, "status %d pages %llu size %lu\n", status, count, page_size);
    for (size_t i = 0; i < count; i++)
        putc((states[i] & VM_PAGE_QUERY_PAGE_CS_VALIDATED) ? '1' : '0', stderr);
    fprintf(stderr, "\n");
    free(states);
    return NULL;
}

void begin_profile(void) {
    pthread_t thread;
    if (pthread_create(&thread, NULL, worker, NULL) == 0)
        pthread_detach(thread);
}
