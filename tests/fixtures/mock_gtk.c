/* Small GTK test double: dispatches a scripted interaction without a display. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <unistd.h>
#include <stdarg.h>
#include <locale.h>

typedef struct Signal { const char *name; void (*callback)(void); void *data; unsigned long id; int blocked; struct Signal *next; } Signal;
typedef struct Obj { const char *tag; char *label; char *path; double value; Signal *signals; struct Obj *next; } Obj;
static Obj *objects, *area, *window, *seek_scale, *volume_scale, *elapsed_label;
static unsigned long next_id=1; static int locale_disabled;
static int (*timer)(void *); static void *timer_data;
static Obj *obj(const char *tag) { Obj *p=calloc(1,sizeof(*p));p->tag=tag;p->next=objects;objects=p;return p; }
static Signal *sig(Obj *o,const char *name) { for(Signal *s=o->signals;s;s=s->next) if(!strcmp(s->name,name)) return s;return NULL; }
static void log_line(const char *text) { const char *f=getenv("NEXORA_TEST_LOG"); if (!f) return; FILE *fp=fopen(f,"a"); if(fp){fprintf(fp,"%s\n",text);fclose(fp);} }
static void emit0(Obj *o,const char *name) { Signal *s=sig(o,name);if(s&&!s->blocked)((void(*)(void*,void*))s->callback)(o,s->data); }
static Obj *button(const char *name) { for(Obj *p=objects;p;p=p->next) if(!strcmp(p->tag,"button")&&p->label&&!strcmp(p->label,name)) return p;return NULL; }
void gtk_disable_setlocale(void) { locale_disabled=1; log_line("gtk:disable-setlocale"); }
void *gtk_application_new(const char *id,unsigned int flags) { (void)id;(void)flags;if(!locale_disabled)setlocale(LC_ALL, "");return obj("app"); }
unsigned long g_signal_connect_data(Obj *o,const char *name,void (*callback)(void),void *data,void *destroy,unsigned int flags) { (void)destroy;(void)flags; Signal *s=calloc(1,sizeof(*s));s->name=strdup(name);s->callback=callback;s->data=data;s->id=next_id++;s->next=o->signals;o->signals=s;return s->id; }
void g_object_unref(void *o) { (void)o; }
void g_signal_handler_block(Obj *o,unsigned long id) { for(Signal*s=o->signals;s;s=s->next)if(s->id==id)s->blocked=1; }
void g_signal_handler_unblock(Obj *o,unsigned long id) { for(Signal*s=o->signals;s;s=s->next)if(s->id==id)s->blocked=0; }
unsigned int g_timeout_add(unsigned int ms,int (*f)(void*),void *data) { (void)ms;timer=f;timer_data=data;return 1; }
int g_source_remove(unsigned int id) { (void)id;timer=NULL;return 1; }
char *g_file_get_path(Obj *f) { return f->path?strdup(f->path):NULL; }
void g_free(void *p) { free(p); }
void *g_value_get_boxed(void *p){return p;}
unsigned long gdk_file_list_get_type(void){return 42;}
void *gdk_file_list_get_files(void *p){return p;}
void *gtk_drop_target_new(unsigned long type,unsigned int actions){(void)type;(void)actions;return obj("drop");}
void *gtk_application_window_new(void *app) { (void)app;window=obj("window");return window; }
void gtk_window_set_icon_name(void*a,const char*b){(void)a;if(!strcmp(b,"io.github.loukiz123_maker.NexoraPlay"))log_line("gtk:window-icon");}
void gtk_window_set_title(void*a,const char*b){(void)a;(void)b;}
void gtk_window_set_default_size(void*a,int b,int c){(void)a;(void)b;(void)c;}
void gtk_window_set_child(void*a,void*b){(void)a;(void)b;}
void gtk_window_present(void *w){(void)w;if(area)emit0(area,"realize");}
void gtk_window_fullscreen(void*a){(void)a;log_line("gtk:fullscreen");}
void gtk_window_unfullscreen(void*a){(void)a;log_line("gtk:unfullscreen");}
#define VOID_INT(n) void n(void*a,int b){(void)a;(void)b;}
VOID_INT(gtk_widget_set_hexpand) VOID_INT(gtk_widget_set_vexpand)
VOID_INT(gtk_widget_set_margin_top) VOID_INT(gtk_widget_set_margin_bottom)
VOID_INT(gtk_widget_set_margin_start) VOID_INT(gtk_widget_set_margin_end)
VOID_INT(gtk_widget_set_sensitive) VOID_INT(gtk_scale_set_draw_value)
void gtk_widget_set_size_request(void*a,int b,int c){(void)a;(void)b;(void)c;}
void gtk_widget_set_tooltip_text(void*a,const char*b){(void)a;(void)b;}
int gtk_widget_get_width(void*a){(void)a;return 640;}
int gtk_widget_get_height(void*a){(void)a;return 480;}
int gtk_widget_get_scale_factor(void*a){(void)a;return 1;}
void gtk_widget_add_controller(void*a,void*b){(void)a;(void)b;}
void *gtk_box_new(int a,int b){(void)a;(void)b;return obj("box");}
void gtk_box_append(void*a,void*b){(void)a;(void)b;}
void *gtk_button_new_with_label(const char *label){Obj*o=obj("button");o->label=strdup(label);return o;}
void gtk_button_set_label(Obj*o,const char*label){free(o->label);o->label=strdup(label);}
void *gtk_label_new(const char *label){Obj*o=obj("label");o->label=strdup(label);if(!elapsed_label&&!strcmp(label,"0:00"))elapsed_label=o;return o;}
void gtk_label_set_text(Obj*o,const char*text){free(o->label);o->label=strdup(text);if(o==elapsed_label&&getenv("NEXORA_TEST_TRACK_SEEK")){char b[100];snprintf(b,sizeof(b),"gtk:elapsed:%s",text);log_line(b);}}
void gtk_label_set_xalign(void*a,float b){(void)a;(void)b;}
void gtk_label_set_ellipsize(void*a,int b){(void)a;(void)b;}
void gtk_label_set_max_width_chars(void*a,int b){(void)a;(void)b;}
void *gtk_combo_box_text_new(void){return obj("combo");}
void gtk_combo_box_text_append_text(Obj*o,const char*b){if(!o->label)o->label=strdup(b);}
void gtk_combo_box_text_remove_all(Obj*o){free(o->label);o->label=NULL;}
void gtk_combo_box_set_active(Obj*o,int i){o->value=i;emit0(o,"changed");}
int gtk_combo_box_get_active(Obj*o){return (int)o->value;}
void *gtk_scale_new_with_range(int a,double b,double c,double d){(void)a;(void)b;(void)c;(void)d;Obj*o=obj("scale");if(!seek_scale)seek_scale=o;else volume_scale=o;return o;}
double gtk_range_get_value(Obj*o){return o->value;}
void gtk_range_set_value(Obj*o,double v){o->value=v;emit0(o,"value-changed");}
void *gtk_gl_area_new(void){area=obj("glarea");return area;}
void gtk_gl_area_make_current(void*a){(void)a;}
void *gtk_gl_area_get_error(void*a){(void)a;return getenv("NEXORA_TEST_GL_FAIL")?(void*)1:NULL;}
void gtk_gl_area_set_auto_render(void*a,int value){(void)a;if(value)log_line("gtk:auto-render");}
void gtk_gl_area_queue_render(Obj*a){Signal*s=sig(a,"render");if(s)((int(*)(void*,void*,void*))s->callback)(a,NULL,s->data);}
void glFlush(void){log_line("gl:flush");}
void glBindFramebuffer(unsigned int target,unsigned int fbo){if(target==0x8D40 && fbo==7)log_line("gl:restore-gtk-fbo");}
unsigned int glCheckFramebufferStatus(unsigned int target){(void)target;return 0x8CD5;}
void glReadPixels(int x,int y,int w,int h,unsigned int fmt,unsigned int typ,void *p){(void)x;(void)y;(void)w;(void)h;(void)fmt;(void)typ;unsigned char *c=p;c[0]=10;c[1]=20;c[2]=30;c[3]=255;}
void glGetIntegerv(unsigned int name,int *value){(void)name;*value=7;}
void *gtk_file_chooser_native_new(const char*a,void*b,int c,const char*d,const char*e){(void)b;(void)c;(void)d;(void)e;Obj*o=obj("dialog");o->label=strdup(a);return o;}
static const char *dialog_path(Obj*dialog){return getenv(dialog->label&&!strcmp(dialog->label,"Открыть субтитры")?"NEXORA_TEST_SUBTITLE":"NEXORA_TEST_CHOOSER");}
void *gtk_file_chooser_get_file(void*a){Obj*dialog=a;const char*path=dialog_path(dialog);if(!path)return NULL;Obj*f=obj("file");f->path=(char*)path;return f;}
void gtk_native_dialog_show(void*a){Obj*dialog=a;Signal*s=sig(dialog,"response");if(s&&dialog_path(dialog))((void(*)(void*,int,void*))s->callback)(a,-3,s->data);}
void gtk_native_dialog_destroy(void*a){Obj*o=a;if(o->label&&!strcmp(o->label,"Открыть субтитры"))log_line("gtk:subtitle-dialog-destroy");else log_line("gtk:file-dialog-destroy");}
void *gtk_event_controller_key_new(void){return obj("controller");}
void *gtk_settings_get_default(void){return obj("settings");}
void g_object_set(void*a,const char*b,...){(void)a;va_list args;va_start(args,b);while(b){int v=va_arg(args,int);if(!strcmp(b,"gtk-primary-button-warps-slider")&&v)log_line("gtk:slider-warps");b=va_arg(args,const char*);}va_end(args);}
int g_application_run(Obj*app,int argc,char **argv){
    if(argc>1){Obj*file=obj("file");file->path=argv[1];Obj*files[]={file};Signal*s=sig(app,"open");if(s)((void(*)(void*,void**,int,const char*,void*))s->callback)(app,(void**)files,1,"",s->data);}
    else emit0(app,"activate");
    if(getenv("NEXORA_TEST_CHOOSER")){Obj*open=button("Открыть файл");if(open)emit0(open,"clicked");}
    const char *drop_path=getenv("NEXORA_TEST_DROP");
    if(drop_path){
        Obj*file=obj("file");file->path=(char*)drop_path;
        struct {void *data;void *next;} list={file,NULL};
        for(Obj*o=objects;o;o=o->next) if(!strcmp(o->tag,"drop")){
            Signal*s=sig(o,"drop");if(s)((int(*)(void*,void*,double,double,void*))s->callback)(o,&list,0,0,s->data);break;
        }
    }
    usleep(30000);
    if(timer)timer(timer_data);
    log_line("gtk:actions");
    if(volume_scale)gtk_range_set_value(volume_scale,55);
    if(seek_scale){gtk_range_set_value(seek_scale,250);gtk_range_set_value(seek_scale,500);gtk_range_set_value(seek_scale,750);}
    Obj *full=button("Полный экран");if(full)emit0(full,"clicked");
    for(Obj*o=objects;o;o=o->next) if(!strcmp(o->tag,"controller")){
        Signal*s=sig(o,"key-pressed");if(s)((int(*)(void*,unsigned int,unsigned int,unsigned int,void*))s->callback)(o,0xff1b,0,0,s->data);break;
    }
    Obj *pause=button("Пауза");if(!pause)pause=button("Воспроизвести");if(pause)emit0(pause,"clicked");
    Obj *back=button("−5 с");if(back)emit0(back,"clicked");
    for(Obj*o=objects;o;o=o->next) if(!strcmp(o->tag,"combo")&&o->label){
        if(!strcmp(o->label,"0,5×"))gtk_combo_box_set_active(o,4);
        else if(!strcmp(o->label,"Без аудио"))gtk_combo_box_set_active(o,2);
        else if(!strcmp(o->label,"Отключены")){gtk_combo_box_set_active(o,1);gtk_combo_box_set_active(o,0);}
    }
    if(getenv("NEXORA_TEST_SUBTITLE") || getenv("NEXORA_TEST_SUBTITLE_OPEN")){Obj*sub=button("Открыть субтитры");if(sub)emit0(sub,"clicked");}
    if(getenv("NEXORA_TEST_FILE_DIALOG_OPEN")){Obj*open=button("Открыть файл");if(open)emit0(open,"clicked");}
    if(getenv("NEXORA_TEST_TRACK_SEEK"))usleep(30000);
    if(timer)timer(timer_data);
    if(getenv("NEXORA_TEST_TRACK_SEEK")){usleep(750000);if(timer)timer(timer_data);}
    if(window){Signal*s=sig(window,"close-request");if(s)((int(*)(void*,void*))s->callback)(window,s->data);}
    if(area)emit0(area,"unrealize");
    return 0;
}
