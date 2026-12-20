/* A test double for exercising Rust's libmpv ABI; it decodes no media. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <stdatomic.h>
#include <unistd.h>

typedef struct { int event_id; int error; uint64_t request; void *data; } Event;
typedef struct { const char *name; int format; void *data; } Property;
static Event event;
static int initialized, render_ready;
static _Atomic int updates, active_waiters;
static void (*update_cb)(void *);
static void *update_data;
static double duration = 90.0, time_pos = 12.0, volume = 75.0;
static int pause_flag;
static Property props[] = {{"duration",5,&duration},{"time-pos",5,&time_pos},{"volume",5,&volume},{"pause",3,&pause_flag}};
static int prop_index;
static void log_line(const char *text) { const char *f=getenv("NEXORA_TEST_LOG"); if (!f) return; FILE *fp=fopen(f,"a"); if(fp){fprintf(fp,"%s\n",text);fclose(fp);} }
void *mpv_create(void) { log_line("create"); return &initialized; }
int mpv_set_option_string(void *p,const char *n,const char *v) { (void)p;(void)n;(void)v; return 0; }
int mpv_initialize(void *p) { (void)p; initialized=1; return 0; }
void mpv_terminate_destroy(void *p) { (void)p; if(active_waiters) log_line("terminate-with-event-waiter"); log_line(render_ready ? "terminate-before-free" : "terminate"); }
const char *mpv_error_string(int error) { (void)error; return "test error"; }
int mpv_observe_property(void *p,uint64_t id,const char *name,int format) { (void)p;(void)id;(void)name;(void)format; return 0; }
int mpv_command_async(void *p,uint64_t id,const char **args) {
    (void)p; (void)id;
    char buf[1024]; snprintf(buf,sizeof(buf),"command:%s:%s",args[0],args[1]?args[1]:""); log_line(buf);
    if(!strcmp(args[0],"loadfile")) {
        if (!render_ready) { log_line("load-before-render"); return -1; }
        updates=1; if(update_cb) update_cb(update_data);
    }
    return 0;
}
const Event *mpv_wait_event(void *p,double timeout) {
    (void)p;(void)timeout; active_waiters++; memset(&event,0,sizeof(event));
    if(updates && prop_index < 4) { event.event_id=22; event.data=&props[prop_index++]; }
    else usleep(1000);
    active_waiters--; return &event;
}
int mpv_render_context_create(void **ctx,void *mpv,void *params) {
    (void)mpv;(void)params; render_ready=1; *ctx=&render_ready; log_line("render-create"); return 0;
}
void mpv_render_context_set_update_callback(void *ctx,void (*cb)(void *),void *data) {
    (void)ctx; update_cb=cb; update_data=data; if(cb) cb(data);
}
int mpv_render_context_render(void *ctx,void *params) { (void)ctx;(void)params; log_line("render-frame"); return 0; }
void mpv_render_context_free(void *ctx) { (void)ctx; render_ready=0; log_line("render-free"); }
