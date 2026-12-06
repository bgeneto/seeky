C     Summarizes daily temperature readings for a weather station.
C     Resume leituras diárias de temperatura de uma estação meteorológica.
      PROGRAM WEATHER_DRIVER
      REAL A, B, RESULT
      A = 0.0
      B = 1.0
      CALL WEATHER_STEP(A, B, RESULT)
      END

      SUBROUTINE WEATHER_STEP(A, B, RESULT)
      REAL A, B, RESULT
      INTEGER I
      RESULT = 0.0
      DO 10 I = 1, 120
      RESULT = RESULT + A * I + B
   10 CONTINUE
      END
